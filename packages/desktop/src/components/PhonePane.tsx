import { For, Show, createSignal } from "solid-js";
import type { PairLink } from "@saturn/protocol";
import { callOn, st, toast } from "../state.ts";

export function PhonePane() {
  const [machine, setMachine] = createSignal<string | null>(null);
  const [pair, setPair] = createSignal<PairLink | null>(null);
  const [busy, setBusy] = createSignal(false);
  const remotes = () => Object.values(st.machines).filter((m) => m.conn === "open");

  const show = async () => {
    setBusy(true);
    try {
      setPair(await callOn(machine(), "pair.link", {}));
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setBusy(false);
    }
  };
  const pick = (m: string) => {
    setMachine(m || null);
    setPair(null);
  };
  const copy = () => void window.saturnHost?.clipboardWrite(pair()!.link).then(() => toast("Copied the link"));

  return (
    <>
      <p class="hint">Scan the code with the Saturn app on your phone, under Machines › Pair, or open the link on the phone.</p>
      <div class="group">
        <Show when={remotes().length}>
          <label class="form-row">
            <span class="form-label">Machine</span>
            <select value={machine() ?? ""} onChange={(e) => pick(e.currentTarget.value)}>
              <option value="">{st.hello?.machine ?? "This machine"}</option>
              <For each={remotes()}>{(m) => <option value={m.name}>{m.name}</option>}</For>
            </select>
          </label>
        </Show>
        <div class="form-row">
          <span class="form-label">
            Pairing code
            <small>It holds this machine's token, so anyone who sees it can connect.</small>
          </span>
          <span class="form-ctl">
            <Show
              when={pair()}
              fallback={
                <button class="btn primary" disabled={busy()} onClick={() => void show()}>
                  Show
                </button>
              }
            >
              <button class="btn" onClick={() => setPair(null)}>
                Hide
              </button>
            </Show>
          </span>
        </div>
      </div>
      <Show when={pair()}>
        {(p) => (
          <>
            <Show when={p().localOnly}>
              <div class="notice bad">
                {p().url} only works on this machine. Set <span class="mono">host</span> under <span class="mono">[daemon]</span> in config.toml to an
                address the phone reaches, such as this machine's Tailscale address, and restart saturnd.
              </div>
            </Show>
            <div class="pair-code">
              <img src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(p().svg)}`} alt="Pairing QR code" width="220" height="220" />
              <div class="pair-url mono">{p().url}</div>
              <button class="btn small" onClick={copy}>
                Copy link
              </button>
            </div>
          </>
        )}
      </Show>
      <p class="page-foot">
        Same as <span class="mono">saturn pair</span> in a terminal.
      </p>
    </>
  );
}
