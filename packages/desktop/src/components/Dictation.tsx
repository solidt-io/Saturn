import { Icon } from "../ui/Icon.tsx";
import { prefs } from "../prefs.ts";
import { keyOf, pretty } from "../keys.ts";
import { Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { callOn, machineOf, focusedId, st, toast } from "../state.ts";

export function Dictation(p: { id: string; visible: boolean; insert: (text: string) => void }) {
  const voice = window.saturnHost?.voice;
  if (!voice) return null;
  const [phase, setPhase] = createSignal<"idle" | "starting" | "recording" | "transcribing">("idle");
  const [remote, setRemote] = createSignal(false);
  const primary = () => st.hello?.machine ?? "Primary daemon";
  const target = () => (remote() ? machineOf(p.id) : null);
  let active: number | undefined;
  let timer: ReturnType<typeof setTimeout>;
  let disposed = false;
  let generation = 0;
  function cancel() {
    generation++;
    clearTimeout(timer);
    if (active !== undefined) void voice!.stop(active, true).catch(() => {});
    active = undefined;
    setPhase("idle");
  }
  async function toggle() {
    if (phase() === "starting" || phase() === "transcribing") return;
    const run = ++generation;
    try {
      if (active === undefined) {
        setPhase("starting");
        const id = await voice!.start();
        if (generation !== run || !p.visible || disposed) {
          await voice!.stop(id, true);
          return;
        }
        active = id;
        setPhase("recording");
        timer = setTimeout(() => void toggle(), 60000);
        return;
      }
      clearTimeout(timer);
      const id = active;
      active = undefined;
      const machine = target();
      setPhase("transcribing");
      const data = await voice!.stop(id, false);
      if (disposed || generation !== run) return;
      const result = await callOn(machine, "voice.transcribe", { data, language: prefs().speech_language });
      if (!disposed && generation === run) p.insert(result);
    } catch (e) {
      if (!disposed && generation === run) toast((e as Error).message, "error");
    } finally {
      if (generation === run && active === undefined) setPhase("idle");
    }
  }
  createEffect(() => {
    if (!p.visible && (phase() === "recording" || phase() === "starting")) cancel();
  });
  const key = () => {
    if (p.visible && focusedId() === p.id && st.view === "terminal") void toggle();
  };
  onMount(() => {
    window.addEventListener("saturn-dictate", key);
    window.addEventListener("pagehide", cancel);
  });
  onCleanup(() => {
    disposed = true;
    cancel();
    window.removeEventListener("saturn-dictate", key);
    window.removeEventListener("pagehide", cancel);
  });
  return (
    <>
      <button
        class={phase() === "idle" ? "icon-btn" : "btn small"}
        aria-label={phase() === "idle" ? "Dictate" : undefined}
        classList={{ primary: phase() === "recording" }}
        disabled={phase() === "starting" || phase() === "transcribing"}
        title={`Dictate ${pretty(keyOf("dictation"))} · Record up to 60 seconds. Audio goes to ${target() ?? primary()} for transcription.`}
        onClick={() => void toggle()}
      >
        <Show when={phase() !== "idle"} fallback={<Icon name="microphone" />}>
          {{ idle: "Dictate", starting: "Starting…", recording: "Stop dictation", transcribing: "Transcribing…" }[phase()]}
        </Show>
      </button>
      <Show when={phase() === "recording"}>
        <button class="btn small" onClick={cancel}>
          Discard
        </button>
      </Show>
      <Show when={machineOf(p.id)}>
        <select
          aria-label="Transcription machine"
          value={remote() ? "session" : "primary"}
          disabled={phase() !== "idle"}
          onChange={(e) => setRemote(e.currentTarget.value === "session")}
        >
          <option value="primary">{primary()}</option>
          <option value="session">{machineOf(p.id)}</option>
        </select>
      </Show>
    </>
  );
}
