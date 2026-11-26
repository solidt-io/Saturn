import { Show, createSignal } from "solid-js";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { agoText, shortPath } from "../format.ts";
import { openSettings } from "./SettingsView.tsx";

const TIME = /^([01]?\d|2[0-3]):[0-5]\d$/;

export function WikiForm(p: { onDone?: () => void; compact?: boolean }) {
  const w = () => st.wiki;
  const [path, setPath] = createSignal(w()?.path ? shortPath(w()!.path!, st.hello?.home) : "~/wiki");
  const [remote, setRemote] = createSignal(w()?.remote ?? "");
  const [syncAt, setSyncAt] = createSignal(w()?.sync.at ?? "");
  const [run, setRun] = createSignal(w()?.maintainer.run ?? "");
  const [at, setAt] = createSignal(w()?.maintainer.at ?? "");
  const [busy, setBusy] = createSignal(false);

  const valid = () => (!syncAt() || TIME.test(syncAt())) && (!at() || TIME.test(at())) && (!run() || run().includes("{prompt}"));

  const save = async () => {
    setBusy(true);
    const r = await attempt(
      call("wiki.setup", {
        path: path(),
        remote: remote().trim() || null,
        syncAt: syncAt().trim() || null,
        maintainerRun: run().trim() || null,
        maintainerAt: at().trim() || null,
      }),
    );
    setBusy(false);
    if (r) {
      setSt("wiki", r);
      toast("Wiki saved");
      p.onDone?.();
    }
  };

  return (
    <div class="wiki-form">
      <div class="group">
        <label class="form-row">
          <span class="form-label">
            Folder
            <small>Plain markdown in a git repo. Created if it does not exist.</small>
          </span>
          <input value={path()} onInput={(e) => setPath(e.currentTarget.value)} spellcheck={false} />
        </label>
        <label class="form-row">
          <span class="form-label">
            Git remote
            <small>Optional. Backs the wiki up and shares it between your machines; each saturnd pulls and pushes.</small>
          </span>
          <input value={remote()} onInput={(e) => setRemote(e.currentTarget.value)} placeholder="git@github.com:you/wiki.git" spellcheck={false} />
        </label>
        <label class="form-row">
          <span class="form-label">Sync daily at</span>
          <input value={syncAt()} onInput={(e) => setSyncAt(e.currentTarget.value)} placeholder="03:30" class="short" />
        </label>
      </div>
      <div class="group">
        <label class="form-row">
          <span class="form-label">
            Maintainer command
            <small>
              Optional. Any CLI that takes a prompt and exits. It runs in the wiki folder as a normal session, and Saturn commits and syncs afterwards.
            </small>
          </span>
          <input
            value={run()}
            onInput={(e) => setRun(e.currentTarget.value)}
            placeholder="claude -p --permission-mode acceptEdits {prompt}"
            spellcheck={false}
          />
        </label>
        <label class="form-row">
          <span class="form-label">Run maintainer at</span>
          <input value={at()} onInput={(e) => setAt(e.currentTarget.value)} placeholder="03:00" class="short" />
        </label>
      </div>
      <Show when={!valid()}>
        <div class="error-text">Times are HH:MM, and the command needs {"{prompt}"}.</div>
      </Show>
      <div class="modal-actions">
        <Show when={p.onDone}>
          <button class="btn" onClick={() => p.onDone?.()}>
            Skip
          </button>
        </Show>
        <button class="btn primary" disabled={busy() || !valid() || !path().trim()} onClick={() => void save()}>
          {w()?.path ? "Save" : "Create wiki"}
        </button>
      </div>
    </div>
  );
}

export function WikiView() {
  const w = () => st.wiki;
  return (
    <div class="page narrow-page">
      <div class="page-head">
        <h1>Wiki</h1>
        <Show when={w()?.exists}>
          <button
            class="btn"
            onClick={async () => {
              const r = await attempt(call("wiki.sync", {}));
              if (r) toast(`Sync: ${r.sync.lastResult}`);
            }}
          >
            Sync now
          </button>
          <Show when={w()?.maintainer.run}>
            <button
              class="btn"
              onClick={async () => {
                const s = await attempt(call("wiki.maintain", {}));
                if (s) {
                  setSt("sessions", s.id, s);
                  openSession(s.id);
                }
              }}
            >
              Run maintainer now
            </button>
          </Show>
        </Show>
      </div>
      <Show when={w()?.path}>
        <div class="group">
          <div class="group-row fact-row">
            <span>Folder</span>
            <span class="fact-v">
              {shortPath(w()!.path!, st.hello?.home)}
              {w()!.exists ? "" : " (missing)"}
            </span>
          </div>
          <div class="group-row fact-row">
            <span>Remote</span>
            <span class="fact-v">{w()!.remote ?? "None"}</span>
          </div>
          <div class="group-row fact-row">
            <span>Last sync</span>
            <span class="fact-v">{w()!.sync.lastRun ? `${agoText(w()!.sync.lastRun!)} · ${w()!.sync.lastResult}` : "Never"}</span>
          </div>
          <div class="group-row fact-row">
            <span>Maintainer</span>
            <span class="fact-v">{w()!.maintainer.lastRun ? agoText(w()!.maintainer.lastRun!) : "Never run"}</span>
          </div>
        </div>
      </Show>
      <Show when={!w()?.path}>
        <WikiForm />
      </Show>
      <p class="hint">
        The wiki also shows up as a project, so you can open a shell or an agent in it. Its folder, remote and schedule are under{" "}
        <button class="linkish" onClick={() => openSettings("wiki")}>
          Settings › Wiki
        </button>
        .
      </p>
    </div>
  );
}
