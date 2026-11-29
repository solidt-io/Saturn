import { For, Match, Show, Switch, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import type { DrawTool } from "../state.ts";
import { machineOf, st, toast } from "../state.ts";
import { keyOf, pretty } from "../keys.ts";
import { prefs } from "../prefs.ts";
import { COLORS } from "../snapshots.ts";
import {
  apps,
  choose,
  closeDevice,
  current,
  device,
  drag,
  follow,
  install,
  introduce,
  key,
  launch,
  refresh,
  restart,
  rotate,
  send,
  shot,
  start,
  stop,
  touch,
  type,
  watch,
  wheel,
} from "../device.ts";
import { openSettings } from "./SettingsView.tsx";
import { set } from "./ThreadPane.tsx";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { type MenuItem, showMenu } from "../ui/Menu.tsx";

const WIDTH = "saturn.deviceWidth";
const PEN = { thin: 2, medium: 4, thick: 8 };

/** Keys from the computer that mean the same on the phone. */
const KEYS = new Set(["Enter", "Backspace", "Delete", "Tab", "Escape", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"]);

function savedWidth(): number {
  try {
    const n = Number(localStorage.getItem(WIDTH));
    return Number.isFinite(n) && n >= 280 ? n : 380;
  } catch {
    return 380;
  }
}

type Point = [number, number];
interface Shape {
  tool: DrawTool;
  color: string;
  size: number;
  pts: Point[];
}

/** Draws shapes given in 0–1 coordinates onto a canvas of w × h, with lines `scale` times as thick. */
function paint(g: CanvasRenderingContext2D, shapes: Shape[], w: number, h: number, scale: number): void {
  g.lineCap = "round";
  g.lineJoin = "round";
  for (const s of shapes) {
    const pts = s.pts.map(([x, y]): Point => [x * w, y * h]);
    const a = pts[0];
    const b = pts[pts.length - 1];
    if (!a || !b) continue;
    g.strokeStyle = s.color;
    g.lineWidth = s.size * scale;
    g.beginPath();
    if (s.tool === "pen") {
      g.moveTo(a[0], a[1]);
      for (const p of pts.slice(1)) g.lineTo(p[0], p[1]);
      if (pts.length === 1) g.lineTo(a[0] + 0.1, a[1]);
    } else if (s.tool === "box") {
      g.rect(Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(b[0] - a[0]), Math.abs(b[1] - a[1]));
    } else {
      const t = Math.atan2(b[1] - a[1], b[0] - a[0]);
      const head = (s.size * 3 + 8) * scale;
      g.moveTo(a[0], a[1]);
      g.lineTo(b[0], b[1]);
      g.moveTo(b[0] - head * Math.cos(t - 0.45), b[1] - head * Math.sin(t - 0.45));
      g.lineTo(b[0], b[1]);
      g.lineTo(b[0] - head * Math.cos(t + 0.45), b[1] - head * Math.sin(t + 0.45));
    }
    g.stroke();
  }
}

/** Marking up a still picture of the screen, then handing it to the session with a note. */
function Marker(p: { url: string; width: number; height: number; box: { w: number; h: number }; done(): void }) {
  let canvas!: HTMLCanvasElement;
  let note!: HTMLTextAreaElement;
  const [shapes, setShapes] = createSignal<Shape[]>([]);
  const [tool, setTool] = createSignal<DrawTool>("arrow");
  const [busy, setBusy] = createSignal(false);
  const size = () => {
    const fit = Math.min(p.box.w / p.width, Math.max(60, p.box.h - 92) / p.height);
    return { w: Math.max(1, Math.floor(p.width * fit)), h: Math.max(1, Math.floor(p.height * fit)) };
  };

  createEffect(() => {
    const { w, h } = size();
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const g = canvas.getContext("2d")!;
    g.clearRect(0, 0, canvas.width, canvas.height);
    paint(g, shapes(), canvas.width, canvas.height, dpr);
  });

  onMount(() => note.focus());

  const at = (e: PointerEvent): Point => {
    const r = canvas.getBoundingClientRect();
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))];
  };
  const down = (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    canvas.setPointerCapture(e.pointerId);
    const s: Shape = { tool: tool(), color: prefs().snap_color, size: PEN[prefs().snap_pen], pts: [at(e)] };
    setShapes([...shapes(), s]);
    const move = (m: PointerEvent) => {
      const pt = at(m);
      s.pts = s.tool === "pen" ? [...s.pts, pt] : [s.pts[0]!, pt];
      setShapes([...shapes()]);
    };
    const up = () => {
      canvas.removeEventListener("pointermove", move);
      canvas.removeEventListener("pointerup", up);
    };
    canvas.addEventListener("pointermove", move);
    canvas.addEventListener("pointerup", up);
  };

  const submit = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      const img = new Image();
      img.src = p.url;
      await img.decode();
      const out = document.createElement("canvas");
      out.width = p.width;
      out.height = p.height;
      const g = out.getContext("2d")!;
      g.drawImage(img, 0, 0);
      paint(g, shapes(), p.width, p.height, p.width / size().w);
      const blob = await new Promise<Blob | null>((r) => out.toBlob(r, "image/png"));
      if (blob && (await send(blob, note.value))) p.done();
    } finally {
      setBusy(false);
    }
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      p.done();
    } else if ((e.ctrlKey || e.metaKey) && e.key === "z") {
      e.preventDefault();
      setShapes(shapes().slice(0, -1));
    }
  };

  return (
    <div class="device-mark" onKeyDown={onKey}>
      <div class="device-mark-tools">
        <For each={["arrow", "box", "pen"] as const}>
          {(t) => (
            <button
              type="button"
              classList={{ "icon-btn": true, small: true, on: tool() === t }}
              aria-pressed={tool() === t}
              onClick={() => setTool(t)}
              title={{ arrow: "Arrow", box: "Box", pen: "Pen" }[t]}
              aria-label={{ arrow: "Arrow", box: "Box", pen: "Pen" }[t]}
            >
              <Icon name={(t === "pen" ? "pencil" : t) as IconName} size={14} />
            </button>
          )}
        </For>
        <span class="device-mark-sep" />
        <For each={COLORS}>
          {(c) => (
            <button
              type="button"
              classList={{ "snap-color": true, sel: prefs().snap_color === c }}
              style={{ "--c": c }}
              onClick={() => set({ snap_color: c })}
              title="Colour"
              aria-label={`Colour ${c}`}
              aria-pressed={prefs().snap_color === c}
            />
          )}
        </For>
        <span class="device-mark-sep" />
        <button
          type="button"
          class="icon-btn small"
          disabled={!shapes().length}
          onClick={() => setShapes(shapes().slice(0, -1))}
          title="Undo (Ctrl+Z)"
          aria-label="Undo"
        >
          <Icon name="undo" size={14} />
        </button>
      </div>
      <div class="device-mark-pic" style={{ width: `${size().w}px`, height: `${size().h}px` }}>
        <img src={p.url} alt="The emulator's screen" draggable={false} />
        <canvas ref={canvas} onPointerDown={down} />
      </div>
      <form
        class="device-mark-note"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <textarea
          ref={note}
          rows={2}
          placeholder="What's wrong here?"
          aria-label="Note for the session"
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              void submit();
            }
          }}
        />
        <div class="device-mark-actions">
          <button type="button" class="btn" onClick={p.done}>
            Cancel
          </button>
          <button type="submit" class="btn primary" disabled={busy()}>
            {busy() ? "Sending…" : "Send to session"}
          </button>
        </div>
      </form>
    </div>
  );
}

/** An Android emulator beside the session: its live screen, which you can use and mark up for the agent. */
export function DevicePane() {
  let body!: HTMLDivElement;
  let screen!: HTMLDivElement;
  const [width, setWidth] = createSignal(savedWidth());
  const [box, setBox] = createSignal({ w: 300, h: 500 });
  const [mark, setMark] = createSignal<{ url: string; width: number; height: number } | null>(null);
  const [taking, setTaking] = createSignal(false);

  createEffect(() => follow(machineOf(st.active)));

  onMount(() => {
    const ro = new ResizeObserver(() => {
      const r = body.getBoundingClientRect();
      setBox({ w: Math.max(80, r.width - 32), h: Math.max(80, r.height - 72) });
    });
    ro.observe(body);
    onCleanup(() => ro.disconnect());
  });

  /** The picture's size in natural pixels as it is turned now. */
  const shape = () => {
    if (device.frame && device.width) return { w: device.width, h: device.height };
    const e = current();
    return e ? { w: e.width, h: e.height } : { w: 9, h: 19.5 };
  };
  const fit = () => {
    const s = shape();
    const k = Math.min(box().w / s.w, box().h / s.h);
    return { w: Math.max(1, Math.floor(s.w * k)), h: Math.max(1, Math.floor(s.h * k)) };
  };
  /** Pixels to ask for: enough for the screen it is shown on, in steps so resizing doesn't restart the stream. */
  const want = () => Math.min(2000, Math.max(120, Math.ceil((fit().w * (window.devicePixelRatio || 1)) / 60) * 60));

  createEffect(
    on(
      () => (current()?.viewable ? device.serial : null),
      (serial) => {
        if (!serial) return;
        let alive = true;
        void watch(serial, want, () => alive);
        onCleanup(() => (alive = false));
      },
    ),
  );

  const grip = (e: PointerEvent) => {
    e.preventDefault();
    const x0 = e.clientX;
    const from = width();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => setWidth(Math.max(280, Math.min(window.innerWidth - 360, from + x0 - m.clientX)));
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      try {
        localStorage.setItem(WIDTH, String(width()));
      } catch {}
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };

  const at = (e: { clientX: number; clientY: number }): [number, number] => {
    const r = screen.getBoundingClientRect();
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))];
  };
  const press = (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    screen.focus();
    screen.setPointerCapture(e.pointerId);
    touch(...at(e), true);
    const move = (m: PointerEvent) => drag(...at(m));
    const up = (u: PointerEvent) => {
      screen.removeEventListener("pointermove", move);
      screen.removeEventListener("pointerup", up);
      screen.removeEventListener("pointercancel", up);
      touch(...at(u), false);
    };
    screen.addEventListener("pointermove", move);
    screen.addEventListener("pointerup", up);
    screen.addEventListener("pointercancel", up);
  };
  const roll = (e: WheelEvent) => {
    e.preventDefault();
    const px = e.deltaMode === 1 ? e.deltaY * 40 : e.deltaMode === 2 ? e.deltaY * 400 : e.deltaY;
    wheel(...at(e), -px / 100);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") {
      e.preventDefault();
      void window.saturnHost?.clipboardRead().then((t) => t && type(t));
      return;
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (KEYS.has(e.key)) {
      e.preventDefault();
      e.stopPropagation();
      key(e.key);
    } else if (e.key.length === 1) {
      e.preventDefault();
      e.stopPropagation();
      type(e.key);
    }
  };

  const takeShot = async () => {
    if (taking()) return;
    setTaking(true);
    try {
      setMark(await shot());
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setTaking(false);
    }
  };

  const pick = (e: MouseEvent) => {
    const l = device.list;
    const running = l?.running ?? [];
    const idle = (l?.avds ?? []).filter((a) => !running.some((r) => r.avd === a.name));
    const items: MenuItem[] = [
      ...running.map((r): MenuItem => ({
        label: `${r.serial === device.serial ? "✓ " : ""}${r.title}`,
        hint: r.viewable ? r.serial : "Can't be shown",
        disabled: !r.viewable,
        run: () => choose(r.serial),
      })),
      ...(running.length && idle.length ? (["sep"] as MenuItem[]) : []),
      ...idle.map((a): MenuItem => ({ label: `Start ${a.title}`, hint: a.api ? `API ${a.api}` : undefined, run: () => void start(a.name) })),
      "sep",
      { label: "Look again", run: () => void refresh() },
    ];
    showMenu(e.currentTarget as HTMLElement, items, "Emulators");
  };

  const appMenu = async (e: MouseEvent) => {
    const el = e.currentTarget as HTMLElement;
    let a;
    try {
      a = await apps();
    } catch (err) {
      return toast(err instanceof Error ? err.message : String(err), "error");
    }
    if (!a) return;
    const has = new Set(a.installed);
    const items: MenuItem[] = [];
    for (const p of a.project) {
      const apk = a.apks.find((k) => k.path.startsWith(`${p.dir}/`)) ?? (a.project.length === 1 ? a.apks[0] : undefined);
      if (has.has(p.package)) items.push({ label: `Open ${p.name}`, hint: p.package, run: () => void launch(p.package) });
      if (apk)
        items.push({
          label: `${has.has(p.package) ? "Reinstall" : "Install"} and open ${p.name}`,
          hint: apk.name,
          run: () => void install(apk.path, p.package),
        });
      if (!has.has(p.package) && !apk) items.push({ label: `${p.name} isn't built yet`, hint: p.package, disabled: true, run: () => {} });
    }
    const loose = a.apks.filter((k) => !items.some((i) => i !== "sep" && i.hint === k.name));
    if (loose.length) {
      if (items.length) items.push("sep");
      for (const k of loose.slice(0, 6)) items.push({ label: `Install ${k.name}`, run: () => void install(k.path) });
    }
    const others = a.installed.filter((p) => !a.project.some((x) => x.package === p));
    if (others.length) {
      if (items.length) items.push("sep");
      for (const p of others.slice(0, 12)) items.push({ label: p, run: () => void launch(p) });
    }
    if (!items.length) items.push({ label: "No apps of your own on it", disabled: true, run: () => {} });
    showMenu(el, items, "Apps");
  };

  const more = (e: MouseEvent) =>
    showMenu(
      e.currentTarget as HTMLElement,
      [
        { label: "Tell the session about it", run: () => void introduce(), disabled: !current() },
        { label: "Copy the serial", run: () => void window.saturnHost?.clipboardWrite(device.serial ?? ""), disabled: !device.serial },
        "sep",
        { label: "Stop the emulator", run: () => void stop(), disabled: !device.serial, danger: true },
        "sep",
        { label: "Emulator settings", run: () => openSettings("device") },
      ],
      "Emulator",
    );

  const e = current;
  const live = () => !!e()?.viewable;
  const starting = () => device.list?.avds.find((a) => a.name === device.starting)?.title ?? device.starting;

  return (
    <section class="device" style={{ width: `${width()}px` }} aria-label="Emulator">
      <div class="browser-grip" onPointerDown={grip} role="separator" aria-orientation="vertical" aria-label="Resize the emulator" />
      <div class="browser-bar">
        <button type="button" class="device-pick" onClick={pick} title="Pick or start an emulator">
          <Icon name="device" size={14} />
          <span>{e()?.title ?? (device.starting ? `Starting ${starting()}…` : "No emulator")}</span>
          <Icon name="updown" size={12} />
        </button>
        <span class="device-gap" />
        <button type="button" class="icon-btn small" disabled={!live()} onClick={rotate} title="Rotate" aria-label="Rotate">
          <Icon name="rotate" size={14} />
        </button>
        <button type="button" class="icon-btn small" disabled={!live()} onClick={(ev) => void appMenu(ev)} title="Apps" aria-label="Apps">
          <Icon name="apps" size={14} />
        </button>
        <button
          type="button"
          classList={{ "icon-btn": true, small: true, on: !!mark() }}
          disabled={!live() || taking()}
          onClick={() => (mark() ? setMark(null) : void takeShot())}
          title="Mark up a screenshot for the session"
          aria-label="Mark up a screenshot"
          aria-pressed={!!mark()}
        >
          <Icon name="pencil" size={14} />
        </button>
        <button
          type="button"
          class="icon-btn small"
          disabled={!device.serial}
          onClick={() => void stop()}
          title="Stop the emulator"
          aria-label="Stop the emulator"
        >
          <Icon name="power" size={14} />
        </button>
        <button type="button" class="icon-btn small" onClick={more} title="More" aria-label="Emulator actions">
          <Icon name="more" size={14} />
        </button>
        <button type="button" class="icon-btn small" onClick={closeDevice} title={`Close (${pretty(keyOf("device"))})`} aria-label="Close the emulator pane">
          <Icon name="x" size={14} />
        </button>
      </div>
      <div class="device-body" ref={body}>
        <Switch>
          <Match when={mark()}>{(m) => <Marker url={m().url} width={m().width} height={m().height} box={box()} done={() => setMark(null)} />}</Match>
          <Match when={live()}>
            <div
              ref={screen}
              class="device-screen"
              classList={{ waking: !e()?.booted }}
              style={{ width: `${fit().w}px`, height: `${fit().h}px` }}
              tabindex={0}
              aria-label={`Screen of ${e()?.title}. Click to tap, type to send keys.`}
              onPointerDown={press}
              onWheel={roll}
              onKeyDown={onKey}
              onContextMenu={(ev) => ev.preventDefault()}
            >
              <Show when={device.frame} fallback={<span class="device-wait">Connecting…</span>}>
                <img src={device.frame!} alt="" draggable={false} />
              </Show>
              <Show when={!e()?.booted}>
                <span class="device-wait">Booting…</span>
              </Show>
            </div>
            <div class="device-nav">
              <button type="button" class="icon-btn small" onClick={() => key("GoBack")} title="Back" aria-label="Back">
                <Icon name="back" size={14} />
              </button>
              <button type="button" class="icon-btn small" onClick={() => key("GoHome")} title="Home" aria-label="Home">
                <Icon name="navhome" size={14} />
              </button>
              <button type="button" class="icon-btn small" onClick={() => key("AppSwitch")} title="Recent apps" aria-label="Recent apps">
                <Icon name="recents" size={14} />
              </button>
            </div>
            <Show when={device.error}>
              <p class="device-error">{device.error}</p>
            </Show>
          </Match>
          <Match when={device.starting}>
            <div class="browser-empty">
              <Icon name="device" size={28} />
              <p>Starting {starting()}…</p>
              <p class="hint">The first start of an emulator can take a minute.</p>
            </div>
          </Match>
          <Match when={!device.list}>
            <div class="browser-empty">
              <p class="hint">{device.error ?? "Looking for emulators…"}</p>
            </div>
          </Match>
          <Match when={true}>
            <Empty />
          </Match>
        </Switch>
      </div>
    </section>
  );
}

function Empty() {
  const l = () => device.list!;
  const hidden = () => l().running.filter((r) => !r.viewable);
  return (
    <div class="browser-empty">
      <Icon name="device" size={28} />
      <Show when={l().avds.length} fallback={<p>{l().problem ?? "There are no Android emulators on this machine."}</p>}>
        <p>Start an emulator</p>
        <div class="device-avds">
          <For each={l().avds.filter((a) => !l().running.some((r) => r.avd === a.name))}>
            {(a) => (
              <button type="button" class="btn" onClick={() => void start(a.name)}>
                {a.title}
                <Show when={a.api}>
                  <span class="hint"> · API {a.api}</span>
                </Show>
              </button>
            )}
          </For>
        </div>
      </Show>
      <For each={hidden()}>
        {(r) => (
          <>
            <p class="hint">{r.title} runs without gRPC, so Saturn can't show it.</p>
            <button type="button" class="btn" onClick={() => void restart(r)}>
              Restart it here
            </button>
          </>
        )}
      </For>
      <p class="hint">
        You see what the agent does on it, can use it yourself and mark up a screenshot for the session. Closing the pane leaves the emulator running; the power
        button stops it.
      </p>
      <Show when={!l().sdk}>
        <button type="button" class="btn" onClick={() => openSettings("device")}>
          Set the Android SDK
        </button>
      </Show>
    </div>
  );
}
