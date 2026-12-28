import { NewProject } from "./ProjectPicker.tsx";
import { keyOf, pretty } from "../keys.ts";
import { For, Show, createMemo, createSignal } from "solid-js";
import { ago } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { statusDot } from "./Sidebar.tsx";
import { currentProject, newShell, openSession, addProject, pickFolders, setSt, st } from "../state.ts";
import { WikiForm } from "./WikiView.tsx";

const SKIP_KEY = "saturn.wikiSkipped";

function skipped(): boolean {
  try {
    return localStorage.getItem(SKIP_KEY) === "1";
  } catch {
    return false;
  }
}

export function Welcome() {
  const [creating, setCreating] = createSignal(false);
  const [wikiDone, setWikiDone] = createSignal(skipped());
  const hasProjects = () => st.projects.some((p) => p.id !== "wiki");
  const needWiki = () => !st.wiki?.path && !wikiDone();

  return (
    <div class="page welcome">
      <Show when={!hasProjects()} fallback={<ProjectHome />}>
        <PageTitle icon="logo">Welcome to Saturn</PageTitle>
        <p class="lead">Terminals, agents and tests, grouped by project and branch.</p>
        <div class="group welcome-steps">
          <div class="step">
            <div class="step-n">1</div>
            <div class="step-body">
              <h2>Add a project</h2>
              <p class="muted">Start with an empty workspace, choose folders on this machine or clone a Git repository.</p>
              <div class="welcome-actions">
                <button class="btn primary" onClick={() => setCreating(true)}><Icon name="plus" size={14}/>New project</button>
                <Show when={creating()}><NewProject close={()=>setCreating(false)} created={()=>setCreating(false)}/></Show>
                <button class="btn" onClick={() => void pickFolders()}>
                  Choose folders
                </button>
                <button class="btn" onClick={addProject}>
                  Clone a git repo
                </button>
              </div>
            </div>
          </div>

          <div classList={{ step: true, done: !needWiki() }}>
            <div class="step-n">2</div>
            <div class="step-body">
              <h2>Wiki (optional)</h2>
              <p class="muted">
                A markdown folder you and your agents share. Saturn can back it up to git, sync it between machines and run a maintainer agent on a schedule.
              </p>
              <Show when={needWiki()} fallback={<p class="muted">{st.wiki?.path ? `Using ${st.wiki.path}` : "Skipped. Set it up later under Wiki."}</p>}>
                <WikiForm
                  onDone={() => {
                    try {
                      localStorage.setItem(SKIP_KEY, "1");
                    } catch {}
                    setWikiDone(true);
                  }}
                />
              </Show>
            </div>
          </div>
        </div>
      </Show>
    </div>
  );
}

function ProjectHome() {
  const recent = createMemo(() => Object.values(st.sessions)
    .filter((s) => !s.parentId && !s.archived && s.projectId === currentProject()?.id)
    .sort((a, b) => b.lastActivity - a.lastActivity)
    .slice(0, 5));

  return (
    <>
      <div>
        <PageTitle icon="folder">{currentProject()?.name ?? "Saturn"}</PageTitle>
        <p class="page-sub project-path">{currentProject()?.repos.map((repo) => repo.path).join(" · ")}</p>
      </div>
      <div class="launch-actions">
        <button onClick={() => setSt({ composer: true, seed: null })}>
          <Icon name="sparkle" size={21} />
          <kbd>{pretty(keyOf("composer"))}</kbd>
          <span>New thread</span>
        </button>
        <button onClick={() => void newShell(currentProject()?.id)}>
          <Icon name="terminal" size={21} />
          <kbd>{pretty(keyOf("shell.new"))}</kbd>
          <span>Open terminal</span>
        </button>
      </div>
      <div class="section-head">
        <h2>Recent activity</h2>
        <button class="linkish" onClick={() => setSt("view", "sessions")}>Search all threads →</button>
      </div>
      <div class="group">
        <For each={recent()} fallback={<p class="muted pad">Start a thread or open a terminal to see it here.</p>}>
          {(s) => (
            <button class="recent-session" onClick={() => openSession(s.id)}>
              <span class={`dot ${statusDot(s)}`} />
              <span class="session-body">
                <span class="session-title">{s.title}</span>
                <span class="session-meta">{[s.agent ?? s.kind, s.branch].filter(Boolean).join(" · ")}</span>
              </span>
              <span class="session-age">{ago(s.lastActivity)}</span>
              <Icon name="chev-r" size={14} />
            </button>
          )}
        </For>
      </div>
    </>
  );
}
