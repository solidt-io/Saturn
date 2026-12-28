import { For, Show, createSignal, createEffect, createResource } from "solid-js";
import type { Snapshot } from "@saturn/protocol";
import { prefs } from "../prefs.ts";
import { type DrawTool, focusedId, openSession, st, toast } from "../state.ts";
import { openSettings } from "./SettingsView.tsx";
import {
  COLORS,
  attach,
  closeSnapshots,
  pendingCapture,
  discardPending,
  retryCapture,
  elapsed,
  globalControls,
  imageUrl,
  overlayCommand,
  pastePath,
  pickWindow,
  pushDraw,
  record,
  sendRecording,
  refreshWindows,
  removeSnapshot,
  setDraw,
  setTool,
  shoot,
  snap,
  stopRecording,
  thumbOf,
} from "../snapshots.ts";
import { set } from "./ThreadPane.tsx";
import { zoom } from "./Images.tsx";
import { Icon } from "../ui/Icon.tsx";
import { showMenu } from "../ui/Menu.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";

const TOOLS: { id: DrawTool; label: string; icon: "pencil" | "arrow" | "box" | "clock" }[] = [
  { id: "pen", label: "Pen", icon: "pencil" },
  { id: "highlight", label: "Highlight for 10 seconds", icon: "clock" },
  { id: "arrow", label: "Arrow", icon: "arrow" },
  { id: "box", label: "Box", icon: "box" },
];

const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

function Thumb(p: { s: Snapshot }) {
  const [url] = createResource(
    () => (p.s.kind === "image" ? p.s.name : null),
    () => (thumbOf(p.s) ? Promise.resolve(thumbOf(p.s)!) : imageUrl(p.s).catch(() => null)),
  );
  return (
    <Show when={p.s.kind === "image" && url()} fallback={<Icon name={p.s.kind === "video" ? "film" : "image"} size={14} />}>
      <img src={url()!} alt="" />
    </Show>
  );
}

function SnapChip(p: { s: Snapshot; sid: string }) {
  const chat = () => st.sessions[p.sid]?.view === "chat";
  const open = (e: MouseEvent) =>
    showMenu(
      e.currentTarget as HTMLElement,
      [
        ...(chat() && p.s.kind === "video" ? [
          { label: "Send frames to agent", run: () => void sendRecording(p.sid, p.s.name, false) },
          { label: "Send frames and narration", run: () => void sendRecording(p.sid, p.s.name, true) },
        ] : []),
        ...(chat() && p.s.kind === "image"
          ? [{ label: "Add to the message", run: () => void attach(p.sid, p.s).catch((x: Error) => toast(x.message, "error")) }]
          : []),
        {
          label: chat() ? "Add the path to the message" : "Paste the path in the terminal",
          run: () => void pastePath(p.sid, p.s).catch((x: Error) => toast(x.message, "error")),
        },
        ...(p.s.kind === "image" ? [{ label: "Open", run: () => void imageUrl(p.s).then(zoom, (x: Error) => toast(x.message, "error")) }] : []),
        { label: "Copy the path", run: () => void window.saturnHost?.clipboardWrite(p.s.path).then(() => toast("Copied the path")) },
        "sep",
        {
          label: "Delete",
          danger: true,
          run: () =>
            void confirmSheet({ title: `Delete ${p.s.name}?`, body: "It is removed from the session's tmp folder.", ok: "Delete", danger: true }).then(
              (yes) => {
                if (yes) void removeSnapshot(p.s);
              },
            ),
        },
      ],
      p.s.name,
    );
  return (
    <button
      class="snap-chip"
      onClick={open}
      title={`${p.s.name} · ${time(p.s.at)}`}
      aria-label={`${p.s.kind === "video" ? "Recording" : "Screenshot"} ${time(p.s.at)}`}
    >
      <Thumb s={p.s} />
    </button>
  );
}

/** The capture bar above a session: pick a window, draw on it, take screenshots and recordings for the session. */
function RecordingControls() {
  return (
    <>
      <button class="btn small danger" onClick={() => void stopRecording()}>
        <Icon name="stop" size={12} />
        Stop {clock(elapsed())}
      </button>
      <button class="btn small" onClick={() => void stopRecording(true)}>Discard recording</button>
    </>
  );
}

export function RecordingStatus() {
  return (
    <Show when={snap.recording && snap.sid && (snap.sid !== focusedId() || st.view !== "terminal")}>
      <div class="snapbar" role="toolbar" aria-label="Recording in progress">
        <Icon name="record" size={12} class="rec-dot" />
        <button class="btn small" onClick={() => openSession(snap.sid!)}>Recording for {st.sessions[snap.sid!]?.title}</button>
        <RecordingControls />
      </div>
    </Show>
  );
}

export function SnapBar() {
  const [mic, setMic] = createSignal(false);
  const sid = () => snap.sid;
  createEffect(() => { sid(); setMic(false); });
  createEffect(() => {
    const id = sid();
    const s = id ? st.sessions[id] : undefined;
    if (id && (!s || s.archived)) void closeSnapshots();
  });
  createEffect(() => {
    void [prefs().snap_color, prefs().snap_pen];
    void pushDraw().catch(() => {});
  });
  const ready = () => !!snap.check?.screenshot;
  const busy = () => !!snap.working || !!snap.countdown;
  return (
    <Show when={sid() && sid() === focusedId() && st.view === "terminal"}>
      <div class="snapbar" role="toolbar" aria-label="Snapshots">
        <Icon name="camera" size={15} class="snap-mark" />
        <Show when={pendingCapture()}>
          {(item) => <>
            <span class="snap-note">Upload failed · local copy until {new Date(item().expires).toLocaleTimeString()}</span>
            <button class="btn small primary" disabled={busy()} onClick={() => void retryCapture()}>{item().send ? "Retry and send" : "Retry upload"}</button>
            <button class="btn small" disabled={busy()} onClick={() => discardPending()}>Discard local copy</button>
          </>}
        </Show>
        <Show
          when={ready()}
          fallback={
            <span class="snap-note">
              <Show when={snap.check} fallback="Checking what this desktop can capture…">
                Snapshots need {snap.check!.missing.join(", ")}. They work on Hyprland, with grim for screenshots and wf-recorder for recordings.
              </Show>
            </span>
          }
        >
          <select
            class="snap-window"
            disabled={!!snap.recording || busy()}
            title={snap.target?.startsWith("screen:") ? "Everything visible on this display will be captured, including notifications" : "Capture a window or entire screen"}
            aria-label="Window or screen to capture"
            onFocus={() => void refreshWindows()}
            onChange={(e) => void pickWindow(e.currentTarget.value || null)}
          >
            <option value="" selected={!snap.target}>
              Choose a window or screen…
            </option>
            <For each={snap.windows}>
              {(w) => (
                <option value={w.id} selected={w.id === snap.target}>
                  {w.saturn ? `Saturn · ${w.title}` : `${w.title || w.app} · ${w.app}`} ({w.workspace})
                </option>
              )}
            </For>
          </select>
          <button
            class="btn small"
            aria-label="Global capture shortcuts"
            aria-pressed={!!snap.shortcuts}
            title={snap.shortcuts ? "Release global shortcuts" : "Ask the desktop for global Stop and Draw shortcuts until Snapshots closes"}
            onClick={() => void globalControls(!snap.shortcuts && !snap.requesting)}
          >
            {snap.requesting ? "Cancel shortcut request" : snap.shortcuts ?? "Global shortcuts"}
          </button>
          <div class="snap-group" role="group" aria-label="Draw">
            <button
              classList={{ "icon-btn": true, on: snap.draw }}
              aria-pressed={snap.draw}
              disabled={!snap.target}
              onClick={() => setDraw(!snap.draw)}
              title={snap.draw ? "Stop drawing (Esc)" : "Draw on the capture"}
              aria-label="Draw on the capture"
            >
              <Icon name="pencil" size={15} />
            </button>
            <For each={TOOLS}>
              {(t) => (
                <button
                  classList={{ "icon-btn": true, small: true, sel: snap.tool === t.id }}
                  aria-pressed={snap.tool === t.id}
                  disabled={!snap.target}
                  onClick={() => setTool(t.id)}
                  title={t.label}
                  aria-label={t.label}
                >
                  <Icon name={t.icon} size={14} />
                </button>
              )}
            </For>
            <For each={COLORS}>
              {(c) => (
                <button
                  classList={{ "snap-color": true, sel: prefs().snap_color === c }}
                  style={{ "--c": c }}
                  aria-pressed={prefs().snap_color === c}
                  disabled={!snap.target}
                  onClick={() => set({ snap_color: c })}
                  aria-label={`Colour ${c}`}
                  title="Colour"
                />
              )}
            </For>
            <button class="icon-btn small" disabled={!snap.target} onClick={() => overlayCommand("undo")} title="Undo the last line" aria-label="Undo">
              <Icon name="undo" size={14} />
            </button>
            <button
              class="icon-btn small"
              disabled={!snap.target}
              onClick={() => overlayCommand("clear")}
              title="Clear the drawing"
              aria-label="Clear the drawing"
            >
              <Icon name="trash" size={14} />
            </button>
          </div>
          <div class="snap-group">
            <button class="btn small" disabled={!snap.target || busy() || !!pendingCapture() || !!snap.recording} onClick={() => void shoot()}>
              <Icon name="camera" size={14} />
              {snap.countdown ? `${snap.countdown}…` : "Screenshot"}
            </button>
            <Show when={snap.check?.region}><button class="btn small" disabled={busy() || !!snap.recording || !!pendingCapture()} onClick={() => void shoot(true)}>Select area</button></Show>
            <label title="Include the default microphone in the video sent to this session’s machine">
              <input type="checkbox" checked={mic()} disabled={!!snap.recording || busy()} onChange={e => setMic(e.currentTarget.checked)} /> Mic
            </label>
            <Show
              when={snap.recording}
              fallback={<>
                <Show when={st.sessions[snap.sid ?? ""]?.view === "chat"}>
                  <button class="btn small primary" disabled={!snap.target || busy() || !!pendingCapture() || !snap.check?.record}
                    title="On stop, send frames and transcribed narration to this chat, then delete the video"
                    onClick={() => void record(mic(),true)}>Record for agent</button>
                </Show>
                <button
                  class="btn small"
                  disabled={!snap.target || busy() || !!pendingCapture() || !snap.check?.record}
                  onClick={() => void record(mic())}
                  title={snap.check?.record ? "" : "Needs wf-recorder"}
                >
                  <Icon name="record" size={12} class="rec-dot" />
                  Record
                </button>
              </>
              }
            >
              <span class="snap-note">Recording visible area · {snap.windows.find(w => w.id === snap.target)?.title} · Keep it uncovered</span>
              <RecordingControls />
            </Show>
          </div>
        </Show>
        <div class="snap-list" aria-label="Snapshots of this session">
          <Show when={snap.working}>
            <span class="snap-note">{snap.working}</span>
          </Show>
          <For each={[...snap.list].reverse()}>{(s) => <SnapChip s={s} sid={sid()!} />}</For>
        </div>
        <button class="icon-btn small" onClick={() => openSettings("snapshots")} title="Snapshot settings" aria-label="Snapshot settings">
          <Icon name="gear" size={14} />
        </button>
        <button class="icon-btn small" disabled={!!snap.recording || busy()} onClick={() => void closeSnapshots()} title="Close Snapshots" aria-label="Close Snapshots">
          <Icon name="x" size={14} />
        </button>
      </div>
    </Show>
  );
}
