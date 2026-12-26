import { NewProject } from "./ProjectPicker.tsx";
import { Icon } from "../ui/Icon.tsx";
import { For, Show, createMemo, createSignal } from "solid-js";
import type { ForgeRepo, Project } from "@saturn/protocol";
import { attempt, call, pickFolders, setSt, st, toast } from "../state.ts";

/** https://, ssh://, file://, scp-style git@host:path, or GitHub's owner/name. */
const GIT_URL = /^(https?:\/\/|ssh:\/\/|git:\/\/|file:\/\/|[\w.-]+@[\w.-]+:)\S+$|^[\w.-]+\/[\w.-]+$/;

export function AddProject() {
  const [blank, setBlank] = createSignal(false);
  const [q, setQ] = createSignal("");
  const [busy, setBusy] = createSignal<string | null>(null);
  const close = () => setSt("adding", false);
  const text = () => q().trim();
  const repos = createMemo(() => {
    const t = text().toLowerCase();
    return (st.forge?.repos ?? [])
      .filter((r) => !r.projectId && (!t || r.name.toLowerCase().includes(t)))
      .sort((a, b) => b.pushedAt - a.pushedAt)
      .slice(0, 50);
  });
  const exact = () => repos().find((r) => r.name.toLowerCase() === text().toLowerCase());
  const url = () => GIT_URL.test(text()) && !exact();

  const done = (p: Project | undefined) => {
    setBusy(null);
    if (!p) return;
    setSt({ adding: false, focusProject: p.id });
    toast(`Cloned to ${p.repos[0]?.path} and added ${p.name}`);
  };
  const fromForge = async (r: ForgeRepo) => {
    setBusy(r.name);
    done(await attempt(call("forge.clone", { forge: r.forge, repo: r.name })));
  };
  const fromUrl = async () => {
    setBusy(text());
    done(await attempt(call("projects.clone", { url: text() })));
  };
  const enter = () => {
    if (busy() || !text()) return;
    if (url()) void fromUrl();
    else if (exact() ?? repos()[0]) void fromForge((exact() ?? repos()[0])!);
  };
  const folders = () => {
    close();
    void pickFolders();
  };
  const empty = () => {
    if (!st.forge?.accounts.length)
      return "No GitHub or Forgejo account is set up, so paste a URL. Accounts go under [forge] in config.toml.";
    if (!st.forge.fetchedAt) return "Loading your repos…";
    return text()
      ? "None of your repos match. Paste a URL to clone any repo."
      : "Every repo of yours is already a project.";
  };

  return (
    <Show
      when={!blank()}
      fallback={<NewProject close={() => setBlank(false)} created={() => setSt({ adding: false, view: "project" })} />}
    >
      <div class="overlay top" onClick={(e) => e.target === e.currentTarget && !busy() && close()}>
        <div class="modal add-project" role="dialog" aria-modal="true" aria-labelledby="add-h">
          <div class="modal-head">
            <h2 id="add-h">Add a project</h2>
            <span class="grow" />
            <button class="btn primary" disabled={!!busy()} onClick={() => setBlank(true)}>
              <Icon name="plus" size={14} />
              New project
            </button>
          </div>
          <div class="add-folders">
            <p class="hint">
              Folders already on this machine. Pick several to keep repos together, like a monorepo and its infra.
            </p>
            <button class="btn" disabled={!!busy()} onClick={folders}>
              Choose folders
            </button>
          </div>
          <label class="field">
            <span>Clone a git repo</span>
            <input
              class="search"
              ref={(el) => queueMicrotask(() => el.focus())}
              value={q()}
              onInput={(e) => setQ(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key !== "Enter") return;
                e.preventDefault();
                enter();
              }}
              placeholder="Search your repos, or paste a URL or owner/name"
              spellcheck={false}
              disabled={!!busy()}
            />
            <small class="muted">It is cloned into forge.clone_dir (~/dev by default) and added as a project.</small>
          </label>
          <div class="repo-list add-repos" role="list">
            <Show when={url()}>
              <button class="repo-row" disabled={!!busy()} onClick={() => void fromUrl()}>
                <span class="repo-name">Clone {text()}</span>
                <span class="repo-meta muted">{busy() === text() ? "Cloning…" : "git URL · Enter"}</span>
              </button>
            </Show>
            <For
              each={repos()}
              fallback={
                <Show when={!url()}>
                  <div class="hint pad">{empty()}</div>
                </Show>
              }
            >
              {(r) => (
                <button class="repo-row" disabled={!!busy()} onClick={() => void fromForge(r)}>
                  <span class="repo-name">{r.name}</span>
                  <span class="repo-meta muted">{busy() === r.name ? "Cloning…" : r.forge}</span>
                </button>
              )}
            </For>
          </div>
        </div>
      </div>
    </Show>
  );
}
