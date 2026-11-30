import { Show, createResource, createSignal } from "solid-js";
import { prefs } from "../prefs.ts";
import { keyOf, pretty } from "../keys.ts";
import { callOn } from "../state.ts";
import { Row, set } from "./ThreadPane.tsx";

export function DeviceSettings() {
  const [sdk, setSdk] = createSignal<string | null>(null);
  const [list, { refetch }] = createResource(() => callOn(null, "device.list", {}).catch(() => null));
  const save = () => {
    const v = sdk();
    if (v === null) return;
    setSdk(null);
    if (v.trim() !== prefs().device_sdk) {
      set({ device_sdk: v.trim() });
      setTimeout(() => void refetch(), 500);
    }
  };
  return (
    <>
      <h2 class="label">Android</h2>
      <div class="group">
        <Row label="Android SDK" hint="Where the emulator and adb are. Empty finds it: ANDROID_HOME, ~/Android/Sdk, or the SDK an emulator last ran from.">
          <input
            type="text"
            spellcheck={false}
            placeholder={list()?.sdk ?? "~/Android/Sdk"}
            aria-label="Android SDK"
            value={sdk() ?? prefs().device_sdk}
            onInput={(e) => setSdk(e.currentTarget.value)}
            onBlur={save}
            onKeyDown={(e) => e.key === "Enter" && save()}
          />
        </Row>
        <Row label="Found">
          <span class="hint">
            <Show when={list()} fallback="…">
              {(l) => (l().sdk ? `${l().sdk} · ${l().avds.length} AVD${l().avds.length === 1 ? "" : "s"}` : (l().problem ?? "No SDK"))}
            </Show>
          </span>
        </Row>
      </div>
      <p class="hint">
        Open the emulator with the phone in a session's title bar or {pretty(keyOf("device"))}. It shows the emulators on the machine the session runs on, live,
        so you see what the agent does with adb. Mark up a screenshot and it goes to the session in front of you, with the emulator's serial.
      </p>
    </>
  );
}
