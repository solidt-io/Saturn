import { RowEditor } from "./ThreadRows.tsx";
import { For, type JSX, Show, createMemo } from "solid-js";
import type { SessionView } from "@saturn/protocol";
import { defaultModel } from "../favorites.ts";
import { type Cards, type ChatWidth, type Fold, type NewSession, type Prefs, type SendKey, type WhileBusy, prefs, setPref } from "../prefs.ts";
import { st, toast } from "../state.ts";
import { Segmented } from "../ui/Segmented.tsx";

export const set = (patch: Partial<Prefs>): void => void setPref(patch).catch((e: Error) => toast(e.message, "error"));

export function Row(p: { label: string; hint?: string; children: JSX.Element }) {
  return (
    <div class="form-row">
      <span class="form-label">
        {p.label}
        <Show when={p.hint}>
          <small>{p.hint}</small>
        </Show>
      </span>
      <span class="form-ctl">{p.children}</span>
    </div>
  );
}

export function Toggle(p: { label: string; checked: boolean; onChange(on: boolean): void }) {
  return <input type="checkbox" role="switch" class="switch" aria-label={p.label} checked={p.checked} onChange={(e) => p.onChange(e.currentTarget.checked)} />;
}

const FOLD = [
  { id: "collapsed" as Fold, label: "Folded" },
  { id: "expanded" as Fold, label: "Open" },
  { id: "hidden" as Fold, label: "Hidden" },
];

export function ThreadPane() {
  const agents = createMemo(() => [...st.agents].sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const agent = () => st.agents.find((a) => a.name === prefs().default_agent);
  const forAgent = (name: string): Partial<Prefs> => {
    const a = st.agents.find((x) => x.name === name);
    return { default_agent: name, default_model: defaultModel(a), default_view: a?.chat ? prefs().default_view : "terminal" };
  };
  const fixed = (on: NewSession) => {
    const first = on === "fixed" && !agent() && agents()[0];
    set({ new_session: on, ...(first ? forAgent(first.name) : {}) });
  };
  return (
    <>
      <h2 class="label">Composer</h2>
      <div class="group">
        <Row label="Open subagents and side chats in">
          <select aria-label="Open subagents and side chats in" value={localStorage.getItem("saturn.childView") ?? "side"}
            onChange={e=>localStorage.setItem("saturn.childView", e.currentTarget.value)}>
            <option value="side">Side pane</option><option value="main">Main view</option>
          </select>
        </Row>
        <Row label="Send with" hint="The other one adds a new line, and so does Shift+Enter.">
          <Segmented<SendKey>
            label="Send with"
            value={prefs().send_key}
            onChange={(v) => set({ send_key: v })}
            options={[
              { id: "enter", label: "Enter" },
              { id: "mod-enter", label: "Ctrl+Enter" },
            ]}
          />
        </Row>
        <Row
          label="While the agent works"
          hint={
            prefs().while_busy === "queue"
              ? "A message waits and goes out when the agent is done."
              : "Pi picks up the message during its turn. Other agents stop and receive the message straight after."
          }
        >
          <Segmented<WhileBusy>
            label="While the agent works"
            value={prefs().while_busy}
            onChange={(v) => set({ while_busy: v })}
            options={[
              { id: "queue", label: "Queue" },
              { id: "steer", label: "Steer" },
            ]}
          />
        </Row>
      </div>
      <h2 class="label">Conversation</h2>
      <div class="group">
        <Row label="Tool calls" hint="Folded gathers the work between two messages in one line. Hidden keeps running and failed ones in view.">
          <Segmented<Fold> label="Tool calls" value={prefs().tool_calls} onChange={(v) => set({ tool_calls: v })} options={FOLD} />
        </Row>
        <Row label="Agent cards" hint="Delegated agents stay counted above the input; hidden keeps the ones waiting for you in view.">
          <Segmented<Cards>
            label="Agent cards"
            value={prefs().agent_cards}
            onChange={(v) => set({ agent_cards: v })}
            options={[
              { id: "shown", label: "Shown" },
              { id: "hidden", label: "Hidden" },
            ]}
          />
        </Row>
        <Row label="Thinking" hint="The agent's reasoning, where it shares it.">
          <Segmented<Fold> label="Thinking" value={prefs().reasoning} onChange={(v) => set({ reasoning: v })} options={FOLD} />
        </Row>
        <Row label="Width">
          <Segmented<ChatWidth>
            label="Width"
            value={prefs().chat_width}
            onChange={(v) => set({ chat_width: v })}
            options={[
              { id: "narrow", label: "Narrow" },
              { id: "comfortable", label: "Comfortable" },
              { id: "wide", label: "Wide" },
              { id: "full", label: "Full" },
            ]}
          />
        </Row>
      </div>
      <RowEditor />
      <h2 class="label">New threads</h2>
      <div class="group">
        <Row label="Start with" hint={prefs().new_session === "last" ? "The agent, model, effort and view you used last." : "The same agent every time."}>
          <Segmented<NewSession>
            label="Start with"
            value={prefs().new_session}
            onChange={fixed}
            options={[
              { id: "last", label: "Last used" },
              { id: "fixed", label: "Always" },
            ]}
          />
        </Row>
        <Show when={prefs().new_session === "fixed"}>
          <Row label="Agent">
            <select aria-label="Default agent" value={prefs().default_agent} onChange={(e) => set(forAgent(e.currentTarget.value))}>
              <For each={agents()}>
                {(a) => (
                  <option value={a.name} selected={a.name === prefs().default_agent}>
                    {a.name}
                  </option>
                )}
              </For>
            </select>
          </Row>
          <Show when={agent()?.models.length}>
            <Row label="Model">
              <select aria-label="Default model" value={prefs().default_model} onChange={(e) => set({ default_model: e.currentTarget.value })}>
                <For each={agent()!.models}>
                  {(m) => (
                    <option value={m} selected={m === prefs().default_model}>
                      {m}
                    </option>
                  )}
                </For>
              </select>
            </Row>
          </Show>
          <Show when={agent()?.chat}>
            <Row label="View">
              <Segmented<SessionView>
                label="Default view"
                value={prefs().default_view}
                onChange={(v) => set({ default_view: v })}
                options={[
                  { id: "chat", label: "Chat" },
                  { id: "terminal", label: "Terminal" },
                ]}
              />
            </Row>
          </Show>
        </Show>
        <Row label="Ask before archiving" hint="Only when the session is still running.">
          <Toggle label="Ask before archiving a running session" checked={prefs().confirm_archive} onChange={(on) => set({ confirm_archive: on })} />
        </Row>
      </div>
      <p class="hint">
        These live under <span class="mono">[app]</span> in this machine's <span class="mono">config.toml</span>.
      </p>
    </>
  );
}
