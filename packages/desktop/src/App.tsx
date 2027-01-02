import { BugReport, reportOpen, setReportOpen } from "./components/BugReport.tsx";
import { PageTitle } from "./ui/Icon.tsx";
import { RecentThreads } from "./components/RecentThreads.tsx";
import { SendToMachine } from "./components/SendToMachine.tsx";
import { BotsView } from "./components/BotsView.tsx";
import {Workers,workerParent,setWorkerParent} from "./components/Workers.tsx";
import { Welcome } from "./components/Welcome.tsx";
import {Workspace} from "./components/Workspace.tsx";
import { focusPane, layout as paneLayout, openPluginPane, toggleEditor, splitShell } from "./editors.ts";
import { For, Match, Show, Switch, createEffect, onCleanup, onMount } from "solid-js";
import type { SessionView } from "@saturn/protocol";
import {
  activeSession,
  focusedId,
  attempt,
  call,
  canSwitch,
  closeTab,
  connOf,
  currentProject,
  init,
  loadSessionInfo,
  machineOf,
  setSt,
  st,
  switchView,
  toggleInspector,
} from "./state.ts";
import { handleKey, keyOf, pretty, title } from "./keys.ts";
import { Sidebar, sessionMenu, statusLabel } from "./components/Sidebar.tsx";
import { NavigationRail, attentionCount, toggleSidebarCollapsed } from "./components/NavigationRail.tsx";
import { prefs } from "./prefs.ts";
import { Inspector } from "./components/Inspector.tsx";
import { Composer } from "./components/Composer.tsx";
import { Palette } from "./components/Palette.tsx";
import { UsageView } from "./components/UsageView.tsx";
import { SkillsView } from "./components/SkillsView.tsx";
import { WikiView } from "./components/WikiView.tsx";
import { SuggestModal } from "./components/SuggestModal.tsx";
import { SettleModal } from "./components/SettleModal.tsx";
import { AddProject } from "./components/AddProject.tsx";
import { MachinesSheet } from "./components/Machines.tsx";
import { UpdatesSheet } from "./components/Updates.tsx";
import { SessionsView } from "./components/SessionsView.tsx";
import { ForgeView } from "./components/ForgeView.tsx";
import { DesignCanvas } from "./components/Design.tsx";
import { projectColor } from "./projectColors.ts";
import { BoardView,taskProject } from "./components/BoardView.tsx";
import { ServicesView } from "./components/ServicesView.tsx";
import { SettingsView } from "./components/SettingsView.tsx";
import { KeysHelp } from "./components/KeysHelp.tsx";
import { Lightbox } from "./components/Images.tsx";
import { Icon } from "./ui/Icon.tsx";
import { MenuHost, showMenu } from "./ui/Menu.tsx";
import { ConfirmHost } from "./ui/Confirm.tsx";
import { Segmented } from "./ui/Segmented.tsx";
import { PluginPage, Slot } from "./components/PluginHost.tsx";
import { layout, pluginPanes, startPlugins } from "./plugins.ts";
import { startSync } from "./sync.ts";
import { watchSounds } from "./sound.ts";
import { canCapture, snap, toggleSnapshots } from "./snapshots.ts";
import { RecordingStatus, SnapBar } from "./components/SnapBar.tsx";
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
      [...sessionMenu(cur), "sep", { label: "Report a bug…", run: () => setReportOpen(true) }, ...pluginPanes().map(p=>({label:"Open "+p.title+" pane",run:()=>openPluginPane(p.key)})), ...(cur.view==="chat" && !cur.parentId && !machineOf(cur.id)?[{label:"Personal workers…",run:()=>setWorkerParent(cur.id)}]:[]), { label: st.inspector ? "Hide Inspector" : "Show Inspector", hint: pretty(keyOf("inspector")), run: toggleInspector }],
      "Session",
    );
  };
  return (
    <header class="titlebar">
      <Show when={prefs().sidebar_collapsed && prefs().nav_position !== "rail"}>
        <button class="sidebar-reopen" onClick={toggleSidebarCollapsed} title="Show sidebar" aria-label="Show sidebar">
          <Icon name="sidebar" size={14} />
          <Show when={attentionCount() > 0}>
            <span class="reopen-badge">{attentionCount()}</span>
          </Show>
        </button>
      </Show>
      <span class="space-icon"><Icon name={s()?.view==="chat"?"chat":s()?"terminal":"folder"}/></span>
      <Show when={s()} fallback={<div class="tb-title muted">{currentProject()?.name ?? "Saturn"}</div>}>
        <div class="tb-title">
          <Show when={st.projects.find((project) => project.id === s()!.projectId)?.name}>{name =>
            <><span class="tb-project" title={name()}>{name()}</span><Icon name="chev-r" size={13}/></>
          }</Show>
          <Show when={st.active && st.active !== s()!.id}>
            <button class="tb-parent" onClick={() => focusPane("main")}>{st.sessions[st.active!]?.title}</button>
            <Icon name="chev-r" size={13} />
          </Show>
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
          <span class="tb-sub">{[s()!.branch, machineOf(s()!.id)].filter(Boolean).join(" · ")}</span>
        </div>
      </Show>
      <div class="tb-tools">
        <Show when={st.active}>
          <button class="icon-btn" title="Close session tab (keeps running)" aria-label="Close session tab" onClick={() => closeTab(st.active!)}>
            <Icon name="x" />
          </button>
        </Show>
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
        <button class="icon-btn" disabled={!s()} onClick={()=>void splitShell()} aria-label="Split terminal" title={title("Split terminal","pane.shell")}><Icon name="terminal"/></button>
        <button classList={{ "icon-btn": true, on: paneLayout().panes.includes("editor") }} disabled={!s()} onClick={toggleEditor}
          title={title("Editor", "editor")} aria-label="Editor" aria-pressed={paneLayout().panes.includes("editor")}>
          <Icon name="pencil" />
        </button>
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
        <button class="icon-btn" onClick={()=>setSt("view","design")} disabled={!st.projects.length}
          title={title("Design canvas","design")} aria-label="Design canvas">
          <Icon name="canvas" />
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
    const id = focusedId();
    if (connOf(id) === "open" && id && st.sessions[id] && !st.repoCfg[id]) void loadSessionInfo(id);
  });

  return (
    <div
      class="app"
      style={{ "--space": prefs().theme_preset === "saturn" ? projectColor(st.view === "board" ? taskProject() : currentProject()?.id) : "var(--acc)" }}
      data-sidebar={layout().sidebar}
      data-sidebar-collapsed={prefs().sidebar_collapsed ? "true" : "false"}
      data-nav-position={prefs().nav_position}
      data-inspector={layout().inspector}
      data-tabs={layout().tabs}
    >
      <Show when={prefs().nav_position === "rail"}>
        <NavigationRail />
      </Show>
      <Sidebar />
      <RecentThreads />
      <div class="main">
        <RecordingStatus />
        <Show when={st.error}>
          <div class="banner error">{st.error}</div>
        </Show>
        <Show when={st.conn !== "open" && !st.error}>
          <div class="banner">{st.conn === "connecting" ? "Connecting to saturnd…" : "Lost connection to saturnd. Retrying…"}</div>
        </Show>
        <Switch>
          <Match when={st.view === "project"}>
            <Welcome />
          </Match>
          <Match when={st.view === "bots"}><BotsView /></Match>
          <Match when={st.view === "design"}>
            <DesignCanvas back={() => setSt("view","terminal")} />
          </Match>
          <Match when={st.view === "board"}>
            <BoardView />
          </Match>
          <Match when={st.view === "usage"}>
            <UsageView />
          </Match>
          <Match when={st.view === "skills"}>
            <div class="page settings narrow-page">
              <div class="page-head"><PageTitle icon="skills">Skills</PageTitle></div>
              <SkillsView />
            </div>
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
            <Workspace />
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
        </div>

        <Show when={st.composer}>
          <Composer />
        </Show>
        <Slot name="statusbar" />
      </div>
      <Show when={reportOpen()}><BugReport /></Show>
      <SendToMachine />
      <Show when={workerParent()}>{id=><Workers parent={id()}/>}</Show>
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
