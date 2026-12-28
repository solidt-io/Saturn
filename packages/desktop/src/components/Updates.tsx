import { For, Show, createResource, createSignal } from "solid-js";
import type { AgentUpdate, Build, UpdateStatus } from "@saturn/protocol";
import { attempt, loadUpdate, setSt, st, startUpdate, updateAgent } from "../state.ts";
import { machineIcon } from "../machines.ts";
import { agoText } from "../format.ts";
import { confirmSheet } from "../ui/Confirm.tsx";

const CHANNELS: [string, string][] = [
  ["nightly", "Nightly"],
  ["stable", "Stable"],
  ["main", "main"],
];

const short = (c: string) => c.slice(0, 9);

function buildText(b: Build | null): string {
  if (!b) return "not an installed build";
  return `${short(b.commit)}${b.dirty ? " (modified)" : ""}${b.time ? ` · ${agoText(b.time * 1000)}` : ""}`;
}

function channelName(key: string): string {
  if (key.startsWith("pr:")) return `PR #${key.slice(3)}`;
  if (key.startsWith("branch:")) return key.slice(7);
  return CHANNELS.find(([k]) => k === key)?.[1] ?? key;
}

/** "pr 12", "#12", "pr:12", "branch:x" or a branch name, as the key saturnd keeps. */
function channelKey(text: string): string {
  const t = text.trim();
  const pr = /^(?:pr[: ]?|#)(\d+)$/i.exec(t);
  if (pr) return `pr:${pr[1]}`;
  return CHANNELS.some(([k]) => k === t) || t.startsWith("branch:") ? t : `branch:${t}`;
}

function Channel(p: { key: string; u: UpdateStatus; busy: boolean }) {
  const [other, setOther] = createSignal(false);
  const custom = () => !CHANNELS.some(([k]) => k === p.u.channel);
  const pick = (key: string) => void attempt(loadUpdate(p.key, { channel: key }));
  return (
    <span class="update-channel">
      <Show
        when={!other()}
        fallback={
          <input
            class="update-other"
            aria-label="Branch or PR"
            placeholder="branch or pr 12"
            autofocus
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.stopPropagation();
                setOther(false);
              }
              if (e.key !== "Enter" || !e.currentTarget.value.trim()) return;
              pick(channelKey(e.currentTarget.value));
              setOther(false);
            }}
            onBlur={() => setOther(false)}
          />
        }
      >
        <select
          aria-label="Channel"
          disabled={p.busy}
          value={p.u.channel}
          onChange={(e) => {
            if (e.currentTarget.value === "other") setOther(true);
            else pick(e.currentTarget.value);
          }}
        >
          <For each={CHANNELS}>{([k, label]) => <option value={k}>{label}</option>}</For>
          <Show when={custom()}>
            <option value={p.u.channel}>{channelName(p.u.channel)}</option>
          </Show>
          <option value="other">Branch or PR…</option>
        </select>
      </Show>
    </span>
  );
}

function Agent(p: { key: string; a: AgentUpdate }) {
  const canUpdate = () => p.a.method === "self" || p.a.method === "npm";
  return (
    <li class="update-agent">
      <span class="update-agent-name">{p.a.name}</span>
      <span class="update-agent-version">
        {p.a.current ?? "?"}
        <Show when={p.a.available}> → {p.a.latest}</Show>
      </span>
      <Show when={p.a.error}>
        <span class="update-error" title={p.a.error!}>
          {p.a.error}
        </span>
      </Show>
      <span class="update-agent-act">
        <Show
          when={p.a.available}
          fallback={
            <Show when={p.a.current}>
              <span class="update-muted">Up to date</span>
            </Show>
          }
        >
          <Show
            when={canUpdate()}
            fallback={
              <span class="update-muted" title={p.a.path}>
                {p.a.method === "nix" ? "From Nix; update your Nix config" : "Installed in a way Saturn can't update"}
              </span>
            }
          >
            <button
              class="btn small"
              disabled={p.a.updating}
              title={p.a.command ?? undefined}
              aria-label={`Update ${p.a.name}`}
              onClick={() => void attempt(updateAgent(p.key, p.a.name))}
            >
              {p.a.updating ? "Updating…" : "Update"}
            </button>
          </Show>
        </Show>
      </span>
    </li>
  );
}

function MachineUpdates(p: { key: string; name: string }) {
  const bundled = () => !p.key && st.bundledService;
  const u = () => st.updates[p.key];
  const running = () => u()?.job?.state === "running";
  const update = async () => {
    const ok = await confirmSheet({
      title: `Update Saturn on ${p.name}?`,
      body: `Installs ${channelName(u()!.channel)} (${short(u()!.latest!.commit)}) and restarts saturnd there. Terminals and chats come back after the restart.`,
      ok: "Update",
    });
    if (ok) await attempt(startUpdate(p.key));
  };
  const rollback = async () => {
    const prev = u()!.previous!;
    const ok = await confirmSheet({
      title: `Go back to the previous Saturn on ${p.name}?`,
      body: `Installs ${short(prev.commit)}${prev.channel ? ` from ${channelName(prev.channel)}` : ""} again and restarts saturnd there.`,
      ok: "Go back",
    });
    if (ok) await attempt(startUpdate(p.key, { rollback: true }));
  };
  return (
    <section class="update-machine" aria-label={p.name}>
      <div class="update-head">
        <span class="update-icon">{machineIcon(p.name)}</span>
        <span class="machine-title">{p.name}</span>
        <Show when={u() && !bundled()} fallback={<Show when={bundled()}><span class="update-muted">Included with desktop</span></Show>}>
          <span class="update-muted">{buildText(u()!.current)}</span>
          <Channel key={p.key} u={u()!} busy={running()} />
        </Show>
      </div>
      <Show
        when={u()}
        fallback={
          <p class="update-muted">
            {st.updatesUnsupported[p.key]
              ? `This Saturn is too old to update from here. Run scripts/install.sh on ${p.name} once.`
              : "Checking…"}
          </p>
        }
      >
        <Show when={!bundled()}>
        <div class="update-saturn">
          <Show when={running()}>
            <p class="update-status">
              {u()!.job!.rollback ? "Going back…" : "Updating…"} <span class="update-log">{u()!.log.at(-1) ?? ""}</span>
            </p>
          </Show>
          <Show when={!running() && u()!.job?.state === "failed"}>
            <p class="update-error">Update failed: {u()!.job!.error}</p>
            <details class="update-changes">
              <summary>Log</summary>
              <pre>{u()!.log.join("\n")}</pre>
            </details>
          </Show>
          <Show when={!running() && u()!.job?.state === "installed" && !u()!.job!.restarted}>
            <p class="update-status">Installed. Restart saturnd on {p.name} to switch.</p>
          </Show>
          <Show when={!running() && u()!.error}>
            <p class="update-error">{u()!.error}</p>
          </Show>
          <Show when={!running() && !u()!.error && u()!.latest}>
            <Show
              when={u()!.available}
              fallback={
                <p class="update-status">
                  {u()!.current ? "Saturn is up to date." : "This saturnd runs from a checkout, not an install, so there is nothing to update."}
                </p>
              }
            >
              <p class="update-status">
                {channelName(u()!.channel)} has {short(u()!.latest!.commit)}
                <Show when={u()!.changes.length}>
                  , {u()!.changes.length} {u()!.changes.length === 1 ? "change" : "changes"} newer
                </Show>
                .
              </p>
              <Show when={u()!.changes.length}>
                <details class="update-changes">
                  <summary>What's new</summary>
                  <ul>
                    <For each={u()!.changes}>
                      {(c) => (
                        <li>
                          <code>{short(c.commit)}</code> {c.subject}
                        </li>
                      )}
                    </For>
                  </ul>
                </details>
              </Show>
            </Show>
          </Show>
          <div class="update-actions">
            <Show when={u()!.available && !running()}>
              <button class="btn primary small" onClick={() => void update()}>
                Update Saturn
              </button>
            </Show>
            <Show when={u()!.previous && !running()}>
              <button class="btn small" onClick={() => void rollback()}>
                Go back to {short(u()!.previous!.commit)}
              </button>
            </Show>
          </div>
        </div>
        </Show>
        <Show when={u()!.agents.length}>
          <ul class="update-agents" aria-label={`Agent CLIs on ${p.name}`}>
            <For each={u()!.agents}>{(a) => <Agent key={p.key} a={a} />}</For>
          </ul>
        </Show>
        <Show when={u()!.checked}>
          <p class="update-muted">Checked {agoText(u()!.checked! * 1000)}</p>
        </Show>
      </Show>
    </section>
  );
}

function DesktopUpdates() {
  const updater = window.saturnHost!.desktopUpdates!;
  const [state, { refetch }] = createResource(() => updater.info());
  const [message, setMessage] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  async function check(channel: "stable" | "nightly") {
    if (channel === "nightly" && state()?.channel !== "nightly") {
      const confirmed = await confirmSheet({
        title: "Switch to Nightly?",
        body: "Nightly builds may break. Switching back waits for a newer stable build.",
        ok: "Switch",
      });
      if (!confirmed) return;
    }
    setBusy(true);
    setMessage("Checking GitHub Releases…");
    try {
      setMessage(await updater.check(channel));
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
      void refetch();
    }
  }

  return (
    <section class="update-machine" aria-label="Desktop app">
      <div class="update-head">
        <span class="machine-title">Desktop app</span>
        <span class="update-muted">{state()?.version}</span>
        <span class="update-channel">
          <select
            aria-label="Desktop release channel"
            disabled={busy() || !state()}
            value={state()?.channel ?? "stable"}
            onChange={(e) => {
              const choice = e.currentTarget.value;
              e.currentTarget.value = state()?.channel ?? "stable";
              void check(choice === "nightly" ? "nightly" : "stable");
            }}
          >
            <option value="stable">Stable</option>
            <option value="nightly">Nightly</option>
          </select>
        </span>
        <button class="btn small" disabled={busy() || !state()} onClick={() => void check(state()!.channel)}>
          Check desktop
        </button>
      </div>
      <Show when={message()}><p class="update-status">{message()}</p></Show>
    </section>
  );
}

export function UpdatesSheet() {
  const close = () => setSt("updatesOpen", false);
  const machines = () => [
    { key: "", name: st.hello?.machine ?? "This machine" },
    ...Object.values(st.machines)
      .filter((m) => m.conn === "open")
      .map((m) => ({ key: m.name, name: m.name })),
  ];
  const checking = () => machines().some((m) => st.updates[m.key]?.checking);
  const check = () => {
    for (const m of machines()) void attempt(loadUpdate(m.key, { check: true }));
  };
  return (
    <div class="overlay top" onClick={(e) => e.target === e.currentTarget && close()}>
      <div class="modal updates-sheet" role="dialog" aria-modal="true" aria-labelledby="updates-h">
        <h2 id="updates-h">Updates</h2>
        <p class="modal-sub">Nothing updates by itself. Saturn checks each machine's channel once an hour.</p>
        <Show when={window.saturnHost?.desktopUpdates}><DesktopUpdates /></Show>
        <Show when={st.uiStale}>
          <p class="update-status">
            saturnd here runs a newer build than this window.{" "}
            <button class="btn small" onClick={() => location.reload()}>
              Reload window
            </button>
          </p>
        </Show>
        <For each={machines()}>{(m) => <MachineUpdates key={m.key} name={m.name} />}</For>
        <div class="modal-actions">
          <button class="btn" disabled={checking()} onClick={check}>
            {checking() ? "Checking…" : "Check now"}
          </button>
          <button class="btn primary" onClick={close}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
