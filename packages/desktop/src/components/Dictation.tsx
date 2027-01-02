import { Icon } from "../ui/Icon.tsx";
import { prefs } from "../prefs.ts";
import { keyOf, pretty } from "../keys.ts";
import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { callOn, machineOf, focusedId, st, toast } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";

export function Dictation(p: { id: string; visible: boolean; insert: (text: string) => void }) {
  const voice = window.saturnHost?.voice;
  if (!voice) return null;
  const [phase, setPhase] = createSignal<"idle" | "starting" | "recording" | "transcribing">("idle");
  const [host, setHost] = createSignal<string>(prefs().voice_host);
  const [elapsedSec, setElapsedSec] = createSignal(0);
  const primary = () => st.hello?.machine ?? "Primary daemon";

  createEffect(() => {
    if (phase() === "idle") setHost(prefs().voice_host);
  });

  const target = () => {
    const h = host();
    if (!h) return null;
    if (h === "__session__") return machineOf(p.id);
    return st.machines[h] ? h : null;
  };

  let active: number | undefined;
  let timer: ReturnType<typeof setTimeout>;
  let clock: ReturnType<typeof setInterval>;
  let startedAt = 0;
  let disposed = false;
  let generation = 0;

  function stopImmediately() {
    generation++;
    clearTimeout(timer);
    clearInterval(clock);
    if (active !== undefined) void voice!.stop(active, true).catch(() => {});
    active = undefined;
    startedAt = 0;
    setElapsedSec(0);
    setPhase("idle");
  }

  async function requestCancel() {
    if (phase() === "recording" && startedAt && Date.now() - startedAt >= 10_000) {
      const ok = await confirmSheet({
        title: "Discard voice recording?",
        body: `You have recorded ${elapsedSec()} seconds of audio. Discard it without transcribing?`,
        ok: "Discard",
        danger: true,
      });
      if (!ok) return;
    }
    stopImmediately();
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
        startedAt = Date.now();
        setElapsedSec(0);
        setPhase("recording");
        clock = setInterval(() => setElapsedSec(Math.floor((Date.now() - startedAt) / 1000)), 500);
        timer = setTimeout(() => void toggle(), 60000);
        return;
      }
      clearTimeout(timer);
      clearInterval(clock);
      const id = active;
      active = undefined;
      startedAt = 0;
      setElapsedSec(0);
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
    if (!p.visible && (phase() === "recording" || phase() === "starting")) stopImmediately();
  });

  const key = () => {
    if (p.visible && focusedId() === p.id && st.view === "terminal") void toggle();
  };

  onMount(() => {
    window.addEventListener("saturn-dictate", key);
    window.addEventListener("pagehide", stopImmediately);
  });
  onCleanup(() => {
    disposed = true;
    stopImmediately();
    window.removeEventListener("saturn-dictate", key);
    window.removeEventListener("pagehide", stopImmediately);
  });

  const remoteHosts = () => Object.keys(st.machines);

  return (
    <>
      <button
        class={phase() === "idle" ? "icon-btn" : "btn small"}
        aria-label={phase() === "idle" ? "Dictate" : undefined}
        classList={{ primary: phase() === "recording" }}
        disabled={phase() === "starting" || phase() === "transcribing"}
        title={`Dictate ${pretty(keyOf("dictation"))} · Audio goes to ${target() ?? primary()} for transcription.`}
        onClick={() => void toggle()}
      >
        <Show when={phase() !== "idle"} fallback={<Icon name="microphone" />}>
          {phase() === "recording"
            ? `Stop (${elapsedSec()}s)`
            : phase() === "starting"
              ? "Starting…"
              : phase() === "transcribing"
                ? "Transcribing…"
                : "Dictate"}
        </Show>
      </button>
      <Show when={phase() === "recording"}>
        <button class="btn small" onClick={() => void requestCancel()}>
          Discard
        </button>
      </Show>
      <Show when={remoteHosts().length > 0}>
        <select
          aria-label="Transcription machine"
          value={host()}
          disabled={phase() !== "idle"}
          onChange={(e) => setHost(e.currentTarget.value)}
        >
          <option value="">{primary()}</option>
          <For each={remoteHosts()}>{(name) => <option value={name}>{name}</option>}</For>
        </select>
      </Show>
    </>
  );
}
