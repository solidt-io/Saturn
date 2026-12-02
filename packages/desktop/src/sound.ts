import { createEffect, createRoot } from "solid-js";
import { type Phase, type Sound, cue } from "./phase.ts";
import { phase, st } from "./state.ts";
import { prefs } from "./prefs.ts";

/** Notes as [hertz, start in seconds]: a repeated knock asks for you, a rising chord says it is over. */
const NOTES: Record<Sound, { wave: OscillatorType; notes: [number, number][] }> = {
  input: { wave: "triangle", notes: [[988, 0], [988, 0.17]] },
  done: { wave: "sine", notes: [[523, 0], [659, 0.09], [784, 0.18]] },
};

const GAP = 1500;

let ctx: AudioContext | null = null;

function audio(): AudioContext | null {
  try {
    ctx ??= new AudioContext();
  } catch {
    return null;
  }
  if (ctx.state === "suspended") ctx.resume().catch(() => {});
  return ctx;
}

export function play(kind: Sound): void {
  const a = audio();
  if (!a) return;
  const { wave, notes } = NOTES[kind];
  const t0 = a.currentTime + 0.02;
  for (const [hz, at] of notes) {
    const o = a.createOscillator();
    const g = a.createGain();
    o.type = wave;
    o.frequency.value = hz;
    g.gain.setValueAtTime(0, t0 + at);
    g.gain.linearRampToValueAtTime(0.16, t0 + at + 0.015);
    g.gain.exponentialRampToValueAtTime(0.0001, t0 + at + 0.4);
    o.connect(g).connect(a.destination);
    o.start(t0 + at);
    o.stop(t0 + at + 0.45);
  }
}

/**
 * Plays a sound when a session starts waiting on you or an agent finishes, unless you are looking at it. A browser
 * only lets audio start after a click or key press, so the first one opens the audio context.
 */
export function watchSounds(): void {
  const prime = () => {
    if (!prefs().sound_input && !prefs().sound_done) return;
    audio();
    for (const ev of ["pointerdown", "keydown"]) window.removeEventListener(ev, prime, true);
  };
  for (const ev of ["pointerdown", "keydown"]) window.addEventListener(ev, prime, true);
  const prev = new Map<string, Phase>();
  const last: Record<Sound, number> = { input: 0, done: 0 };
  createRoot(() =>
    createEffect(() => {
      const shown = st.view === "terminal" ? st.active : null;
      const ids = new Set<string>();
      let want: Sound | null = null;
      for (const s of Object.values(st.sessions)) {
        ids.add(s.id);
        const now = phase(s);
        const was = prev.get(s.id);
        prev.set(s.id, now);
        if (was === undefined || was === now || (s.id === shown && document.hasFocus())) continue;
        const c = cue(was, now, s.kind === "agent");
        if (c === "input" || (c && !want)) want = c;
      }
      for (const id of prev.keys()) if (!ids.has(id)) prev.delete(id);
      if (!want || !(want === "input" ? prefs().sound_input : prefs().sound_done)) return;
      if (Date.now() - last[want] < GAP) return;
      last[want] = Date.now();
      play(want);
    }),
  );
}
