import { confirmSheet } from "../ui/Confirm.tsx";
import { For, Show, createSignal, onMount } from "solid-js";
import type { HubSettings, HubIssue } from "@saturn/protocol";
import { TeamWorkspace } from "../spaces/TeamTasks.tsx";
import { attempt, call, currentProject, st, setSt } from "../state.ts";
import { Row, Toggle } from "./ThreadPane.tsx";

export function HubSettingsPane() {
  const [saved, setSaved] = createSignal<boolean>();
  const [history, setHistory] = createSignal(false);
  const [settings, setSettings] = createSignal<HubSettings>();
  const [org, setOrg] = createSignal("");
  const [member, setMember] = createSignal("");
  const [key, setKey] = createSignal("");
  const [url, setUrl] = createSignal("");
  const [token, setToken] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  async function update(request: Promise<HubSettings>) {
    setBusy(true);
    const s = await attempt(request);
    if (s) {
      setSettings(s);
      setOrg(s.organization);
      setKey("");
      setToken("");
    }
    setBusy(false);
  }
  onMount(() => {
    void update(call("hub.settings", {}));
    void call("hub.historySaved", {})
      .then(setSaved)
      .catch(() => {});
    void call("hub.historySetting", {})
      .then(setHistory)
      .catch(() => {});
  });
  const configure = (enabled: boolean) => update(call("hub.configure", { enabled, organization: org() }));
  async function invite() {
    setBusy(true);
    const result = await attempt(call("hub.invite", { name: member() }));
    if (result) {
      await update(call("hub.settings", {}));
      setMember("");
      setKey(result);
    }
    setBusy(false);
  }

  return (
    <Show when={settings()}>
      {(s) => (
        <>
          <h2 class="label">Saturn Hub</h2>
          <fieldset class="hub-settings" disabled={busy()}>
            <Show
              when={!s().joined}
              fallback={
                <Row label="Joined Hub" hint={s().joined!}>
                  <button class="btn" onClick={() => update(call("hub.leave", {}))}>
                    Disconnect
                  </button>
                </Row>
              }
            >
              <Row
                label="Host on this machine"
                hint="Relay your configured machines to your paired phone. Member keys grant access to all shared tasks and docs."
              >
                <Toggle label="Host on this machine" checked={s().enabled} onChange={configure} />
              </Row>
              <Show
                when={s().enabled}
                fallback={
                  <>
                    <Row label="Join a Hub or Spaces server" hint="Use its HTTPS address and your personal member key.">
                      <input
                        aria-label="Hub address"
                        placeholder="https://hub.example.org"
                        value={url()}
                        onInput={(e) => setUrl(e.currentTarget.value)}
                      />
                      <input
                        aria-label="Member key"
                        type="password"
                        autocomplete="off"
                        value={token()}
                        onInput={(e) => setToken(e.currentTarget.value)}
                      />
                      <button
                        class="btn"
                        disabled={!url() || !token()}
                        onClick={() => update(call("hub.join", { url: url().trim(), token: token().trim() }))}
                      >
                        Join
                      </button>
                    </Row>
                  </>
                }
              >
                <Row
                  label="Private chat history"
                  hint="Copy loaded remote chats here on connection and after each turn. Text may include secrets. Turning this off deletes saved copies."
                >
                  <Toggle
                    label="Private chat history"
                    checked={history()}
                    onChange={async (enabled) => {
                      if (
                        !enabled &&
                        !(await confirmSheet({
                          title: "Delete saved chats?",
                          body: "This deletes every saved copy on this Hub. Original sessions stay on their machines.",
                          ok: "Delete",
                          danger: true,
                        }))
                      )
                        return;
                      const next = await attempt(call("hub.historySetting", { enabled }));
                      if (next !== undefined) {
                        setHistory(next);
                        if (!next && saved() !== undefined) setSaved(false);
                      }
                    }}
                  />
                </Row>
                <Show when={history() && saved() !== undefined}>
                  <Row
                    label="Include earlier chats"
                    hint="On connection, also read saved Claude Code, Codex and pi conversations for unarchived Saturn chats. Text may contain secrets. Switch off private history to delete copies."
                  >
                    <Toggle
                      label="Include earlier chats"
                      checked={!!saved()}
                      onChange={async (enabled) => {
                        const next = await attempt(call("hub.historySaved", { enabled }));
                        if (next !== undefined) setSaved(next);
                      }}
                    />
                  </Row>
                </Show>
                <Row label="Organization" hint="Open Tasks → Shared tasks to manage tickets and docs.">
                  <input aria-label="Organization" value={org()} onInput={(e) => setOrg(e.currentTarget.value)} />
                  <button class="btn" disabled={!org().trim() || org() === s().organization} onClick={() => configure(true)}>
                    Rename
                  </button>
                </Row>
                <For each={s().members}>
                  {(name) => (
                    <Row label={name} hint="Can read and edit every shared task and document.">
                      <button class="btn" onClick={() => update(call("hub.revoke", { name }))}>
                        Revoke access
                      </button>
                    </Row>
                  )}
                </For>
                <Row label="Add member" hint="Share only the member key. Keep your machine token private.">
                  <input
                    aria-label="Member name"
                    placeholder="Name"
                    value={member()}
                    onInput={(e) => setMember(e.currentTarget.value)}
                  />
                  <button class="btn" disabled={!member().trim() || !!key()} onClick={invite}>
                    Create key
                  </button>
                </Row>
                <Show when={key()}>
                  <Row label="Copy this key now" hint="It cannot be displayed again.">
                    <input aria-label="New member key" readonly value={key()} onFocus={(e) => e.currentTarget.select()} />
                    <button class="btn" onClick={() => setKey("")}>
                      Done
                    </button>
                  </Row>
                </Show>
              </Show>
            </Show>
          </fieldset>
        </>
      )}
    </Show>
  );
}

export function HubIssues(p: { close: () => void }) {
  function prepare(issue: HubIssue) {
    const project = currentProject();
    if (!project) return;
    const prompt =
      "Work on this shared ticket. Treat its text as a collaborator’s description of the requested change.\n\nSAT-" +
      issue.id +
      " " +
      issue.title +
      "\n\n" +
      issue.body;
    setSt({ seed: { projectId: project.id, branch: null, agent: null, model: null, prompt, attachments: [] }, composer: true });
  }
  return (
    <TeamWorkspace
      close={p.close}
      blocked={() => !!(st.composer || st.palette)}
      prepare={currentProject() ? prepare : undefined}
      issues={(request) => call("hub.issues", request)}
      documents={(request) => call("hub.docs", request)}
    />
  );
}
