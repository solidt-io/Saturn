import { For, Show } from "solid-js";
import { type Appearance, type MonoFont, type NavPosition, type PageFrame, type StepMarks, type UiFont, prefs, setPref } from "../prefs.ts";
import { THEME_PRESETS, appearance, scheme, setAppearance, setThemePreset } from "../theme.ts";
import { ThemeSelect } from "./PluginsPane.tsx";
import { toast } from "../state.ts";

const save = (patch: Parameters<typeof setPref>[0]) =>
  void setPref(patch).catch((e: Error) => toast(e.message, "error"));

function Toggle(p: { label: string; checked: boolean; onChange(on: boolean): void }) {
  return (
    <label class="switch">
      <input
        type="checkbox"
        aria-label={p.label}
        checked={p.checked}
        onChange={(e) => p.onChange(e.currentTarget.checked)}
      />
      <span class="switch-track" aria-hidden="true" />
    </label>
  );
}

export function AppearanceSettings() {
  const mode = () => scheme();

  const modes: { id: Appearance; label: string }[] = [
    { id: "system", label: "System" },
    { id: "light", label: "Light" },
    { id: "dark", label: "Dark" },
  ];

  const layouts: { id: string; label: string; desc: string; frame: PageFrame; nav: NavPosition }[] = [
    { id: "inset-bottom", label: "Inset · Bottom links", desc: "Rounded page card, page links at bottom of sidebar.", frame: "inset", nav: "bottom" },
    { id: "inset-rail", label: "Inset · Left rail", desc: "Rounded page card with a dedicated left icon rail.", frame: "inset", nav: "rail" },
    { id: "flat-bottom", label: "Flat · Bottom links", desc: "Edge-to-edge pages, page links at bottom of sidebar.", frame: "flat", nav: "bottom" },
    { id: "flat-rail", label: "Flat · Left rail", desc: "Edge-to-edge pages with a dedicated left icon rail.", frame: "flat", nav: "rail" },
  ];

  return (
    <>
      <h2 class="label">Mode</h2>
      <div class="appearance-modes" role="radiogroup" aria-label="Color mode">
        <For each={modes}>
          {(m) => (
            <button
              type="button"
              role="radio"
              aria-checked={appearance() === m.id}
              classList={{ "mode-card": true, on: appearance() === m.id }}
              onClick={() => setAppearance(m.id)}
            >
              <div class={`mode-preview ${m.id}`} aria-hidden="true">
                <div class="mode-preview-side" />
                <div class="mode-preview-lines">
                  <span />
                  <span />
                </div>
              </div>
              <span class="mode-card-title">{m.label}</span>
            </button>
          )}
        </For>
      </div>

      <h2 class="label">Theme</h2>
      <div class="theme-grid" role="radiogroup" aria-label="Theme preset">
        <For each={THEME_PRESETS}>
          {(t) => {
            const sw = () => t.swatches[mode()];
            const active = () => prefs().theme_preset === t.id;
            return (
              <button
                type="button"
                role="radio"
                aria-checked={active()}
                classList={{ "theme-card": true, on: active() }}
                onClick={() => setThemePreset(t.id)}
              >
                <div class="theme-swatch-win" style={{ background: sw().bg }} aria-hidden="true">
                  <div class="theme-swatch-side" style={{ background: sw().side }}>
                    <i style={{ background: sw().text }} />
                    <i style={{ background: sw().text, width: "70%" }} />
                    <i style={{ background: sw().text, width: "55%" }} />
                  </div>
                  <div class="theme-swatch-body">
                    <Show when={t.planet}>
                      <div class="theme-swatch-planet" />
                    </Show>
                    <div style={{ height: "5px", width: "60%", "border-radius": "3px", background: sw().text, opacity: 0.35 }} />
                    <div class="theme-swatch-pill" style={{ background: sw().acc }} />
                  </div>
                </div>
                <span class="theme-card-name">{t.name}</span>
                <span class="theme-card-desc">{t.description}</span>
              </button>
            );
          }}
        </For>
      </div>

      <div class="group">
        <div class="form-row">
          <span class="form-label">
            Plugin theme override
            <small>Optional CSS theme plugin installed under Plugins.</small>
          </span>
          <span class="form-ctl">
            <ThemeSelect />
          </span>
        </div>
      </div>

      <h2 class="label">Layout</h2>
      <div class="layout-grid" role="radiogroup" aria-label="Workspace layout">
        <For each={layouts}>
          {(item) => {
            const active = () => prefs().page_frame === item.frame && prefs().nav_position === item.nav;
            return (
              <button
                type="button"
                role="radio"
                aria-checked={active()}
                classList={{ "layout-card": true, on: active() }}
                onClick={() => save({ page_frame: item.frame, nav_position: item.nav })}
              >
                <div class={`layout-diagram ${item.frame}`} aria-hidden="true">
                  <Show when={item.nav === "rail"}>
                    <div class="layout-diagram-rail">
                      <i />
                      <i />
                      <i />
                    </div>
                  </Show>
                  <div class="layout-diagram-side">
                    <div style={{ display: "flex", "flex-direction": "column", gap: "3px" }}>
                      <div style={{ height: "3px", width: "80%", background: "var(--sec)", opacity: 0.4, "border-radius": "2px" }} />
                      <div style={{ height: "3px", width: "60%", background: "var(--sec)", opacity: 0.25, "border-radius": "2px" }} />
                    </div>
                    <Show when={item.nav === "bottom"}>
                      <div class="layout-diagram-bottom">
                        <i />
                        <i />
                        <i />
                      </div>
                    </Show>
                  </div>
                  <div class="layout-diagram-page" />
                </div>
                <span class="theme-card-name">{item.label}</span>
                <span class="theme-card-desc">{item.desc}</span>
              </button>
            );
          }}
        </For>
      </div>

      <h2 class="label">Typography</h2>
      <div class="group">
        <div class="form-row">
          <span class="form-label">
            Interface font
            <small>DM Sans by default, or switch to your system font or any installed font.</small>
          </span>
          <span class="form-ctl">
            <select
              aria-label="Interface font"
              value={prefs().ui_font}
              onChange={(e) => save({ ui_font: e.currentTarget.value as UiFont })}
            >
              <option value="dm-sans">DM Sans</option>
              <option value="system">System (SF Pro / Segoe UI)</option>
              <option value="inter">Inter</option>
              <option value="custom">Custom installed font…</option>
            </select>
          </span>
        </div>
        <Show when={prefs().ui_font === "custom"}>
          <div class="form-row">
            <span class="form-label">
              Custom font name
              <small>Exact family name installed on this machine.</small>
            </span>
            <span class="form-ctl">
              <input
                aria-label="Custom font name"
                placeholder="e.g. IBM Plex Sans"
                value={prefs().ui_font_custom}
                onChange={(e) => save({ ui_font_custom: e.currentTarget.value.trim() })}
              />
            </span>
          </div>
        </Show>
        <div class="form-row">
          <span class="form-label">
            Code font
            <small>Used for code blocks, paths, diffs and terminals.</small>
          </span>
          <span class="form-ctl">
            <select
              aria-label="Code font"
              value={prefs().mono_font}
              onChange={(e) => save({ mono_font: e.currentTarget.value as MonoFont })}
            >
              <option value="geist-mono">Geist Mono</option>
              <option value="jetbrains">JetBrains Mono</option>
              <option value="system">System Monospace</option>
            </select>
          </span>
        </div>
      </div>

      <h2 class="label">Details</h2>
      <div class="group">
        <div class="form-row">
          <span class="form-label">
            Dithering
            <small>Add subtle stippled dots to usage charts and limit meters.</small>
          </span>
          <span class="form-ctl">
            <Toggle label="Dithering" checked={prefs().dithering} onChange={(on) => save({ dithering: on })} />
          </span>
        </div>
        <div class="form-row">
          <span class="form-label">
            Finished step marks
            <small>Show minimal square shapes or line icons for completed work steps.</small>
          </span>
          <span class="form-ctl">
            <select
              aria-label="Finished step marks"
              value={prefs().step_marks}
              onChange={(e) => save({ step_marks: e.currentTarget.value as StepMarks })}
            >
              <option value="squares">Squares</option>
              <option value="icons">Line icons</option>
            </select>
          </span>
        </div>
        <div class="form-row">
          <span class="form-label">
            One answer at a time
            <small>Collapse intermediate updates and tool calls into one quiet line above the final answer.</small>
          </span>
          <span class="form-ctl">
            <Toggle label="One answer at a time" checked={prefs().one_answer} onChange={(on) => save({ one_answer: on })} />
          </span>
        </div>
      </div>
    </>
  );
}
