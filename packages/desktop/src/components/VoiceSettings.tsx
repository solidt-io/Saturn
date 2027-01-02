import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import type { VoiceModelInfo, VoiceModelsState } from "@saturn/protocol";
import { prefs, setPref } from "../prefs.ts";
import { callOn, st, toast } from "../state.ts";
import { Icon } from "../ui/Icon.tsx";
import { Segmented } from "../ui/Segmented.tsx";

type SortKey = "recommended" | "accuracy" | "speed" | "size";

function formatSize(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(2)} GB`;
  return `${Math.round(bytes / 1e6)} MB`;
}

const ROLE_LABEL: Record<string, string> = {
  accurate: "More accurate",
  recommended: "Recommended",
  faster: "Faster",
};

export function VoiceSettings() {
  const [sort, setSort] = createSignal<SortKey>("recommended");
  const [downloadedOnly, setDownloadedOnly] = createSignal(false);
  const [state, setState] = createSignal<VoiceModelsState | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [err, setErr] = createSignal("");

  const hostMachine = () => {
    const h = prefs().voice_host;
    return h && st.machines[h] ? h : null;
  };

  const langKey = () => (prefs().speech_language === "da" ? "da" : prefs().speech_language === "en" ? "en" : "multi");
  const accuracyOf = (m: VoiceModelInfo) => m.accuracy[langKey()];

  const save = (patch: Parameters<typeof setPref>[0]) =>
    void setPref(patch).catch((e: Error) => toast(e.message, "error"));

  async function refresh(silent = false) {
    if (!silent) setLoading(true);
    try {
      const res = await callOn(hostMachine(), "voice.models.list", {});
      setState(res);
      setErr("");
    } catch (e) {
      setErr((e as Error).message || "Could not load voice models from this machine");
    } finally {
      if (!silent) setLoading(false);
    }
  }

  createEffect(() => {
    hostMachine();
    void refresh(false);
  });

  // Poll while any model is downloading so progress bars update smoothly.
  createEffect(() => {
    const busy = state()?.models.some((m) => m.downloading);
    if (!busy) return;
    const timer = setInterval(() => void refresh(true), 1200);
    onCleanup(() => clearInterval(timer));
  });

  async function download(id: string) {
    try {
      const res = await callOn(hostMachine(), "voice.models.download", { id });
      setState(res);
      toast("Started downloading voice model");
    } catch (e) {
      toast((e as Error).message, "error");
    }
  }

  async function select(id: string) {
    try {
      const res = await callOn(hostMachine(), "voice.models.select", { id });
      setState(res);
      toast("Active voice model updated");
    } catch (e) {
      toast((e as Error).message, "error");
    }
  }

  async function remove(id: string) {
    try {
      const res = await callOn(hostMachine(), "voice.models.remove", { id });
      setState(res);
      toast("Removed voice model");
    } catch (e) {
      toast((e as Error).message, "error");
    }
  }

  const featured = createMemo(() => {
    const models = state()?.models ?? [];
    const order = ["accurate", "recommended", "faster"] as const;
    return order.map((role) => models.find((m) => m.role === role)).filter((m): m is VoiceModelInfo => !!m);
  });

  const rows = createMemo(() => {
    let list = [...(state()?.models ?? [])];
    if (downloadedOnly()) list = list.filter((m) => m.downloaded || m.downloading);
    const s = sort();
    if (s === "accuracy") list.sort((a, b) => accuracyOf(b) - accuracyOf(a));
    else if (s === "speed") list.sort((a, b) => b.speed - a.speed);
    else if (s === "size") list.sort((a, b) => a.sizeBytes - b.sizeBytes);
    return list;
  });

  const machines = () => Object.values(st.machines);

  return (
    <>
      <h2 class="label">Transcription host</h2>
      <div class="group">
        <div class="form-row">
          <span class="form-label">
            Transcribe on
            <small>Choose this machine or your Saturn Hub so desktop and mobile share one downloaded Whisper model.</small>
          </span>
          <span class="form-ctl">
            <select
              aria-label="Transcription machine"
              value={prefs().voice_host}
              onChange={(e) => save({ voice_host: e.currentTarget.value })}
            >
              <option value="">{st.hello?.machine ?? "This machine"} (local)</option>
              <For each={machines()}>
                {(m) => (
                  <option value={m.name}>
                    {m.name} {m.conn === "open" ? "· online" : "· offline"}
                  </option>
                )}
              </For>
            </select>
          </span>
        </div>
        <div class="form-row">
          <span class="form-label">
            Speech language
            <small>Used for dictation, narration, and accuracy comparison below.</small>
          </span>
          <span class="form-ctl">
            <Segmented<"auto" | "da" | "en">
              label="Speech language"
              value={prefs().speech_language}
              onChange={(v) => save({ speech_language: v })}
              options={[
                { id: "auto", label: "Auto" },
                { id: "da", label: "Dansk" },
                { id: "en", label: "English" },
              ]}
            />
          </span>
        </div>
      </div>

      <Show when={err()}>
        <div class="banner error" style={{ "border-radius": "8px", "margin-bottom": "12px" }}>{err()}</div>
      </Show>

      <Show when={state() && !state()!.whisperInstalled}>
        <p class="hint">
          <code>whisper-cli</code> was not found on <b>{hostMachine() ?? st.hello?.machine ?? "this machine"}</b>. Install <code>whisper-cpp</code> (included in Saturn's Nix flake) to transcribe locally.
        </p>
      </Show>

      <Show when={featured().length > 0}>
        <h2 class="label">Suggested for {prefs().speech_language === "da" ? "Dansk" : prefs().speech_language === "en" ? "English" : "Multilingual"}</h2>
        <div class="voice-featured">
          <For each={featured()}>
            {(m) => (
              <div classList={{ "voice-pick": true, on: m.active }}>
                <span class="voice-role">{ROLE_LABEL[m.role!]}</span>
                <strong class="voice-pick-name">{m.name}</strong>
                <div class="voice-pick-meta">
                  <span>{accuracyOf(m).toFixed(1)}% acc</span>
                  <span>·</span>
                  <span>{m.speed}× speed</span>
                  <span>·</span>
                  <span>{formatSize(m.sizeBytes)}</span>
                </div>
                <div class="voice-pick-actions">
                  <Show
                    when={m.downloaded}
                    fallback={
                      <button
                        type="button"
                        class="btn small primary"
                        disabled={m.downloading}
                        onClick={() => void download(m.id)}
                      >
                        {m.downloading ? `Downloading ${m.progress ?? 0}%…` : "Download"}
                      </button>
                    }
                  >
                    <button
                      type="button"
                      classList={{ btn: true, small: true, primary: !m.active }}
                      disabled={m.active}
                      onClick={() => void select(m.id)}
                    >
                      {m.active ? "Active" : "Use model"}
                    </button>
                  </Show>
                </div>
              </div>
            )}
          </For>
        </div>
      </Show>

      <div class="voice-table-head">
        <h2 class="label" style={{ margin: 0 }}>Transcription models</h2>
        <span class="grow" />
        <label class="annot-meta-check">
          <input type="checkbox" checked={downloadedOnly()} onChange={(e) => setDownloadedOnly(e.currentTarget.checked)} />
          <span>Downloaded only</span>
        </label>
        <select aria-label="Sort models" value={sort()} onChange={(e) => setSort(e.currentTarget.value as SortKey)}>
          <option value="recommended">Recommended</option>
          <option value="accuracy">Most accurate</option>
          <option value="speed">Fastest</option>
          <option value="size">Smallest</option>
        </select>
        <button type="button" class="icon-btn small" title="Refresh" onClick={() => void refresh(false)} disabled={loading()}>
          <Icon name="refresh" size={14} />
        </button>
      </div>

      <div class="group">
        <table class="spend-table voice-table">
          <thead>
            <tr>
              <th>Model</th>
              <th class="num">Accuracy</th>
              <th class="num">Speed</th>
              <th class="num">Size</th>
              <th class="num">Action</th>
            </tr>
          </thead>
          <tbody>
            <For each={rows()} fallback={<tr><td colspan="5" class="muted">{loading() ? "Loading…" : "No matching models."}</td></tr>}>
              {(m) => (
                <tr>
                  <td>
                    <div class="voice-row-name">
                      <b>{m.name}</b>
                      <Show when={m.active}>
                        <span class="chip">Active</span>
                      </Show>
                    </div>
                    <div class="muted small">{m.description}</div>
                    <Show when={m.error}>
                      <div class="error-text small">{m.error}</div>
                    </Show>
                    <Show when={m.downloading}>
                      <div class="meter" style={{ "margin-top": "4px" }}>
                        <div class="meter-fill tone-ok" style={{ width: `${m.progress ?? 0}%` }} />
                      </div>
                    </Show>
                  </td>
                  <td class="num">{accuracyOf(m).toFixed(1)}%</td>
                  <td class="num">{m.speed}×</td>
                  <td class="num">{formatSize(m.sizeBytes)}</td>
                  <td class="num">
                    <div style={{ display: "inline-flex", gap: "6px", "align-items": "center" }}>
                      <Show
                        when={m.downloaded}
                        fallback={
                          <button type="button" class="btn small" disabled={m.downloading} onClick={() => void download(m.id)}>
                            {m.downloading ? `${m.progress ?? 0}%` : "Download"}
                          </button>
                        }
                      >
                        <Show when={!m.active}>
                          <button type="button" class="btn small primary" onClick={() => void select(m.id)}>
                            Use
                          </button>
                        </Show>
                        <button type="button" class="icon-btn small" title="Remove model file" onClick={() => void remove(m.id)}>
                          <Icon name="trash" size={13} />
                        </button>
                      </Show>
                    </div>
                  </td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </div>
      <Show when={state()}>
        {(s) => (
          <p class="hint">
            Models on <b>{hostMachine() ?? st.hello?.machine ?? "this machine"}</b> are stored in <span class="mono">{s().modelsDir}</span>.
            <Show when={s().envOverride}>
              {" "}Fallback env override: <span class="mono">{s().envOverride}</span>.
            </Show>
          </p>
        )}
      </Show>
    </>
  );
}
