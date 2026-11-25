import { createEffect, onCleanup, onMount } from "solid-js";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import { call, onPty, st } from "../state.ts";
import { combo, isAppShortcut, keyOf } from "../keys.ts";

const theme = {
  background: "#0F1115",
  foreground: "#E6E8EB",
  cursor: "#E0A458",
  cursorAccent: "#0F1115",
  selectionBackground: "#5A432580",
  black: "#1B1F26",
  red: "#F47067",
  green: "#57C785",
  yellow: "#E0A458",
  blue: "#6CB6FF",
  magenta: "#DCBDFB",
  cyan: "#56D4DD",
  white: "#C9CED6",
  brightBlack: "#5C6470",
  brightRed: "#FF938A",
  brightGreen: "#7EE2A8",
  brightYellow: "#F2C287",
  brightBlue: "#96D0FF",
  brightMagenta: "#E6CCFF",
  brightCyan: "#7EE6EC",
  brightWhite: "#F0F2F4",
};

export function Terminal(p: { id: string; visible: boolean }) {
  let el!: HTMLDivElement;

  onMount(() => {
    const term = new XTerm({
      theme,
      fontFamily: "'JetBrains Mono', 'Symbols Nerd Font Mono', monospace",
      fontSize: 13,
      lineHeight: 1.15,
      scrollback: 10_000,
      cursorBlink: true,
      allowProposedApi: true,
      macOptionIsMeta: true,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon((_e, uri) => void window.saturnHost?.openExternal(uri)));
    term.open(el);
    try {
      const gl = new WebglAddon();
      gl.onContextLoss(() => gl.dispose());
      term.loadAddon(gl);
    } catch {}

    let ready = false;
    let queue: string[] = [];
    const off = onPty(
      p.id,
      (d) => (ready ? term.write(d) : queue.push(d)),
      () => {},
    );

    const attach = async (reset: boolean): Promise<void> => {
      ready = false;
      queue = [];
      try {
        fit.fit();
      } catch {}
      const r = await call("pty.attach", { id: p.id, cols: term.cols, rows: term.rows }).catch(() => null);
      if (!r) return;
      if (reset) term.reset();
      term.write(r.scrollback);
      for (const d of queue) term.write(d);
      // WebKitGTK draws the replay into the WebGL canvas but only shows it once the layer is composited again.
      term.write("", () =>
        requestAnimationFrame(() => {
          el.style.opacity = "0.999";
          requestAnimationFrame(() => (el.style.opacity = ""));
        }),
      );
      queue = [];
      ready = true;
    };

    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return !isAppShortcut(e);
      const c = combo(e);
      if (c === keyOf("terminal.copy")) {
        const sel = term.getSelection();
        if (sel) void window.saturnHost?.clipboardWrite(sel);
        return false;
      }
      if (c === keyOf("terminal.paste")) {
        void window.saturnHost?.clipboardRead().then((t) => t && term.paste(t));
        return false;
      }
      return !isAppShortcut(e);
    });
    term.onData((data) => void call("pty.input", { id: p.id, data }).catch(() => {}));
    term.onResize(({ cols, rows }) => void call("pty.resize", { id: p.id, cols, rows }).catch(() => {}));

    const ro = new ResizeObserver(() => {
      if (!p.visible || !el.offsetWidth) return;
      try {
        fit.fit();
      } catch {}
    });
    ro.observe(el);

    let first = true;
    createEffect(() => {
      if (st.conn !== "open") return;
      void attach(!first);
      first = false;
    });
    createEffect(() => {
      if (!p.visible) return;
      requestAnimationFrame(() => {
        try {
          fit.fit();
        } catch {}
        if (!st.palette && !st.composer) term.focus();
      });
    });
    createEffect(() => {
      if (p.visible && !st.palette && !st.composer && !st.suggest) requestAnimationFrame(() => term.focus());
    });

    onCleanup(() => {
      off();
      ro.disconnect();
      term.dispose();
    });
  });

  return <div class="term" classList={{ hidden: !p.visible }} ref={el} />;
}
