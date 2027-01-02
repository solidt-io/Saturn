import { For, Show, createResource } from "solid-js";
import { type PenWidth, type SnapAfter, prefs } from "../prefs.ts";
import { keyOf, pretty } from "../keys.ts";
import { COLORS } from "../snapshots.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { Row, set } from "./ThreadPane.tsx";

const n = <T extends number>(v: T): `${T}` => `${v}`;

export function SnapshotsPane() {
  const host = window.saturnHost?.capture;
  const [check] = createResource(() => host?.check() ?? Promise.resolve(null));
  const state = (ok: boolean | undefined) => (ok ? <span class="chip ok">Ready</span> : <span class="chip warn">Missing</span>);
  return (
    <>
      <h2 class="label">This desktop</h2>
      <div class="group">
        <Show when={host} fallback={<p class="group-note">Snapshots work in the Saturn desktop app.</p>}>
          <Row label="Screenshots" hint="Hyprland and grim">
            {state(check()?.screenshot)}
          </Row>
          <Row label="Recordings" hint="Hyprland and wf-recorder">
            {state(check()?.record)}
          </Row>
        </Show>
      </div>
      <h2 class="label">Screenshots</h2>
      <div class="group">
        <Row label="After a screenshot" hint="A chat gets the picture in its message; a terminal gets the file's path.">
          <Segmented<SnapAfter>
            label="After a screenshot"
            value={prefs().snap_after}
            onChange={(v) => set({ snap_after: v })}
            options={[
              { id: "attach", label: "Add to the session" },
              { id: "keep", label: "Just keep it" },
            ]}
          />
        </Row>
        <Row label="Wait first" hint="Time to open a menu or hover what you want in the picture.">
          <Segmented<string>
            label="Wait before a screenshot"
            value={n(prefs().snap_delay)}
            onChange={(v) => set({ snap_delay: Number(v) })}
            options={[
              { id: "0", label: "No" },
              { id: "3", label: "3 s" },
              { id: "5", label: "5 s" },
            ]}
          />
        </Row>
      </div>
      <h2 class="label">Recordings</h2>
      <div class="group">
        <Row label="Speech language" hint="Applies to dictation and recorded narration on the server.">
          <Segmented<"auto" | "da" | "en">
            label="Speech language"
            value={prefs().speech_language}
            onChange={(v) => set({ speech_language: v })}
            options={[
              { id: "auto", label: "Auto" },
              { id: "da", label: "Dansk" },
              { id: "en", label: "English" },
            ]}
          />
        </Row>
        <Row label="Frame rate">
          <Segmented<string>
            label="Frame rate"
            value={n(prefs().snap_fps)}
            onChange={(v) => set({ snap_fps: Number(v) })}
            options={[
              { id: "15", label: "15" },
              { id: "30", label: "30" },
              { id: "60", label: "60" },
            ]}
          />
        </Row>
        <Row label="Stop after" hint="Automatic stop time. Video uploads support up to 8 GiB.">
          <Segmented<string>
            label="Stop a recording after"
            value={n(prefs().snap_limit)}
            onChange={(v) => set({ snap_limit: Number(v) })}
            options={[
              { id: "1", label: "1 min" },
              { id: "5", label: "5 min" },
              { id: "15", label: "15 min" },
              { id: "30", label: "30 min" },
              { id: "60", label: "60 min" },
            ]}
          />
        </Row>
      </div>
      <h2 class="label">Drawing</h2>
      <div class="group">
        <Row label="Line">
          <Segmented<PenWidth>
            label="Line"
            value={prefs().snap_pen}
            onChange={(v) => set({ snap_pen: v })}
            options={[
              { id: "thin", label: "Thin" },
              { id: "medium", label: "Medium" },
              { id: "thick", label: "Thick" },
            ]}
          />
        </Row>
        <Row label="Colour">
          <span class="snap-colors" role="radiogroup" aria-label="Colour">
            <For each={COLORS}>
              {(c) => (
                <button
                  role="radio"
                  classList={{ "snap-color": true, sel: prefs().snap_color === c }}
                  style={{ "--c": c }}
                  aria-checked={prefs().snap_color === c}
                  onClick={() => set({ snap_color: c })}
                  aria-label={`Colour ${c}`}
                />
              )}
            </For>
          </span>
        </Row>
      </div>
      <p class="hint">
        Open the bar with the camera in a session's title bar or {pretty(keyOf("snapshots"))}. Pick a screen or window, start recording, then select the pencil. Move to the bottom edge while drawing to show the tools.
        P draws, H highlights, T highlights for 10 seconds, E erases, C clears everything and Ctrl+Z undoes a stroke.
        Esc returns control to the desktop. Ctrl+Alt+R stops recording and removes the drawing layer.
        Each completed stroke saves a picture. Record for agent prioritizes these pictures and includes the folder and MP4 paths. Recordings stay in a tmp folder for the session on its machine, <span class="mono">&lt;state&gt;/tmp/&lt;session&gt;/snapshots</span>, where its agent can open
        them, and the folder is deleted when you settle the session.
      </p>
    </>
  );
}
