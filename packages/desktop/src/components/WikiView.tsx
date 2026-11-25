import { Show, createSignal } from "solid-js";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { agoText, shortPath } from "../format.ts";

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
      <label class="field">
        <span>Folder</span>
        <input value={path()} onInput={(e) => setPath(e.currentTarget.value)} spellcheck={false} />
        <small class="muted">Plain markdown in a git repo. Created if it does not exist.</small>
      </label>
      <label class="field">
        <span>Git remote (optional)</span>
        <input value={remote()} onInput={(e) => setRemote(e.currentTarget.value)} placeholder="git@github.com:you/wiki.git" spellcheck={false} />
        <small class="muted">Used for backup and for sharing the wiki between your machines. Each saturnd pulls and pushes.</small>
      </label>
      <div class="field-row">
        <label class="field">
          <span>Sync daily at</span>
          <input value={syncAt()} onInput={(e) => setSyncAt(e.currentTarget.value)} placeholder="03:30" class="short" />
        </label>
        <label class="field">
          <span>Maintainer at</span>
          <input value={at()} onInput={(e) => setAt(e.currentTarget.value)} placeholder="03:00" class="short" />
        </label>
      </div>
      <label class="field">
        <span>Maintainer command (optional)</span>
        <input value={run()} onInput={(e) => setRun(e.currentTarget.value)} placeholder="claude -p --permission-mode acceptEdits {prompt}" spellcheck={false} />
        <small class="muted">
          Any CLI that takes a prompt and exits. It runs in the wiki folder as a normal session, so you can read what it did. Saturn commits
          and syncs afterwards.
        </small>
      </label>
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
    <div class="page">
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
        <dl class="facts wide">
          <dt>folder</dt>
          <dd>
            {shortPath(w()!.path!, st.hello?.home)}
            {w()!.exists ? "" : " (missing)"}
          </dd>
          <dt>remote</dt>
          <dd>{w()!.remote ?? "none"}</dd>
          <dt>last sync</dt>
          <dd>{w()!.sync.lastRun ? `${agoText(w()!.sync.lastRun!)} · ${w()!.sync.lastResult}` : "never"}</dd>
          <dt>maintainer</dt>
          <dd>{w()!.maintainer.lastRun ? agoText(w()!.maintainer.lastRun!) : "never run"}</dd>
        </dl>
      </Show>
      <div class="card">
        <WikiForm />
      </div>
      <p class="hint">
        Settle writes session summaries to <code>projects/&lt;project&gt;/sessions/</code> in this wiki, unless a project has its own wiki folder. The wiki
        also shows up as a project, so you can open a shell or an agent in it.
      </p>
    </div>
  );
}
