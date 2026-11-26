import { keyOf, pretty } from "../keys.ts";
import { Show, createSignal } from "solid-js";
import { addProject, pickFolders, setSt, st } from "../state.ts";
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
  const [wikiDone, setWikiDone] = createSignal(skipped());
  const hasProjects = () => st.projects.some((p) => p.id !== "wiki");
  const needWiki = () => !st.wiki?.path && !wikiDone();

  return (
    <div class="page welcome">
      <h1>Welcome to Saturn</h1>
      <p class="lead">Terminals, agents and tests, grouped by project and branch. Two quick steps.</p>
      <div class="group welcome-steps">
        <div classList={{ step: true, done: hasProjects() }}>
          <div class="step-n">1</div>
          <div class="step-body">
            <h2>Add a project</h2>
            <p class="muted">Pick one or more folders, or clone a git repo. A project can hold several repos, like a monorepo plus its infra.</p>
            <div class="welcome-actions">
              <button class="btn primary" onClick={() => void pickFolders()}>
                {hasProjects() ? "Add folders" : "Choose folders"}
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

        <Show when={hasProjects()}>
          <div class="step">
            <div class="step-n">→</div>
            <div class="step-body">
              <h2>Start working</h2>
              <p class="muted">
                <kbd>{pretty(keyOf("composer"))}</kbd> starts an agent, <kbd>{pretty(keyOf("shell.new"))}</kbd> opens a shell,{" "}
                <kbd>{pretty(keyOf("palette"))}</kbd> finds everything else and <kbd>{pretty(keyOf("keys.help"))}</kbd> lists every shortcut.
              </p>
              <button class="btn primary" onClick={() => setSt("composer", true)}>
                New session
              </button>
            </div>
          </div>
        </Show>
      </div>
    </div>
  );
}
