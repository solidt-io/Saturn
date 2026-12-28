import { ownerOf, members } from "../workspaceStore.ts";
import { focusPane } from "../editors.ts";
import { normalizeTerminalContextText, type TerminalContextSelection } from "../t3/terminalContext.ts";
import { terminalSelections, updateSelections } from "../terminalSelections.ts";
import { createSignal, Show, createEffect, onCleanup, onMount } from "solid-js";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import { call, callOn, connOf, listenOn, onPty, st } from "../state.ts";
import { combo, isAppShortcut, keyOf } from "../keys.ts";
import { termTheme } from "../theme.ts";
import { openLink } from "../browser.ts";

export function Terminal(p: { id: string; visible: boolean; focused:boolean; via?: {hub:string|null; name:string} }) {
  let el!: HTMLDivElement;
  const [selection,select]=createSignal<TerminalContextSelection>();
  const target=()=>{
    if(p.via || !p.visible)return;
    const root=ownerOf(p.id)??p.id;
    return [root,...members(root)].find(id=>st.sessions[id]?.view==="chat" && !st.sessions[id]?.archived);
  };
  let clear=()=>{};
  function attachSelection(){
    const id=target(), value=selection();
    if(!id || !value)return;
    updateSelections(id,[...terminalSelections(id),value]);
    clear();
    focusPane(id===st.active?"main":id);
  }

  onMount(() => {
    const term = new XTerm({
      theme: termTheme(),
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
    term.loadAddon(new WebLinksAddon((_e, uri) => openLink(uri)));
    term.open(el);
    clear=()=>term.clearSelection();
    term.onSelectionChange(()=>{
      const pos=term.getSelectionPosition();
      const text=normalizeTerminalContextText(term.getSelection());
      select(pos && text ? {terminalId:p.id,terminalLabel:st.sessions[p.id]?.title||"Terminal",
        lineStart:pos.start.y+1,lineEnd:Math.max(pos.start.y+1,pos.end.y+Number(pos.end.x>0)),text}:undefined);
    });
    try {
      const gl = new WebglAddon();
      gl.onContextLoss(() => gl.dispose());
      term.loadAddon(gl);
    } catch {}

    let ready = false;
    let queue: string[] = [];
    const route = p.via;
    const remote = (method: "pty.attach"|"pty.resize"|"pty.input"|"pty.detach", args = {}) =>
      callOn(route!.hub,"hub.pty",{name:route!.name,method,params:{id:p.id,...args}});
    const write = (data:string) => ready ? term.write(data) : queue.push(data);
    const off = route ? listenOn(route.hub,"hub.pty.data", event => {
      if (event.name === route.name && event.id === p.id) write(event.data);
    }) : onPty(
      p.id,
      write,
      () => {},
    );

    const attach = async (reset: boolean): Promise<void> => {
      ready = false;
      el.setAttribute("aria-busy","true");
      queue = [];
      try {
        fit.fit();
      } catch {}
      const size = {cols:term.cols, rows:term.rows};
      const r = await (route ? remote("pty.attach",size) : call("pty.attach",{id:p.id,...size}))
        .catch((e:Error) => {if(route) term.writeln("Unable to connect: " + e.message); return null;});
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
      el.setAttribute("aria-busy","false");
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
    term.onData((data) => {
      if (route && !ready) return;
      void (route ? remote("pty.input",{data}) : call("pty.input",{id:p.id,data})).catch(() => {
        if (route && ready) { ready=false; term.writeln("\r\nConnection lost. Reopen this terminal."); }
      });
    });
    term.onResize(({ cols, rows }) => {
      if (route && !ready) return;
      void (route ? remote("pty.resize",{cols,rows}) : call("pty.resize",{id:p.id,cols,rows})).catch(() => {});
    });

    const ro = new ResizeObserver(() => {
      if (!p.visible || !el.offsetWidth) return;
      try {
        fit.fit();
      } catch {}
    });
    ro.observe(el);

    createEffect(() => (term.options.theme = termTheme()));

    let first = true;
    createEffect(() => {
      if ((route ? (route.hub ? st.machines[route.hub]?.conn : st.conn) : connOf(p.id)) !== "open") {
        if (route && ready) { ready=false; term.writeln("\r\nHub disconnected. Waiting to reconnect…"); }
        return;
      }
      void attach(!first);
      first = false;
    });
    createEffect(() => {
      if (!p.visible) return;
      requestAnimationFrame(() => {
        try {
          fit.fit();
        } catch {}
        if (p.focused && !st.palette && !st.composer && !document.activeElement?.matches(".pane-divider")) term.focus();
      });
    });
    createEffect(() => {
      if (p.focused && !st.palette && !st.composer && !st.suggest) requestAnimationFrame(() => {if(p.focused && !document.activeElement?.matches(".pane-divider"))term.focus();});
    });

    onCleanup(() => {
      off();
      void (route ? remote("pty.detach") : call("pty.detach",{id:p.id})).catch(()=>{});
      ro.disconnect();
      term.dispose();
    });
  });

  return <><div class="term" classList={{ hidden: !p.visible }} ref={el} />
    <Show when={selection() && target()}>{id=>
      <button class="terminal-attach btn" title={"Add selection to "+st.sessions[id()]?.title}
        onMouseDown={e=>e.preventDefault()} onClick={attachSelection}>Add to chat</button>
    }</Show></>;
}
