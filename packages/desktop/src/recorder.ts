import { drawTools } from "./drawTools.ts";
import { ICONS } from "./ui/icons.ts";
import { colors, type ToolbarState } from "./recording.ts";

const button = (id: string) => document.querySelector<HTMLButtonElement>("#" + id)!;
const lead = button("lead");
const mic = button("mic");
const output = document.querySelector("output")!;
const bar = document.querySelector<HTMLElement>("#level")!;
const palette = document.querySelector("#colors")!;
const tell = (event: string) => window.ipc?.postMessage(JSON.stringify({event}));
let state: ToolbarState | undefined;
let lastSignal = 0;
let lastSample = 0;
const clock = (s: number) => Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
const tools = [
  { id: "interact", label: "Interact", icon: "" },
  ...drawTools,
  { id: "undo", label: "Undo", icon: "undo" },
  { id: "clear", label: "Clear", icon: "trash" },
].map(({ id, label, icon }) => {
  const b = document.createElement("button");
  const shortcut = drawTools.find(t => t.id === id)?.key ?? (id === "undo" ? "Ctrl+Z" : id === "clear" ? "C" : "Esc");
  b.title = label + " (" + shortcut + ")";
  b.onmouseenter = b.onfocus = () => hint(b.title);
  b.onmouseleave = b.onblur = () => hint();
  b.setAttribute("aria-label", label);
  if (icon) b.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24">' + ICONS[icon as keyof typeof ICONS] + '</svg>';
  else b.textContent = label;
  b.onclick = () => tell(["interact", "undo", "clear"].includes(id) ? id : "tool:" + id);
  palette.before(b);
  return { id, b };
});
const swatches = colors.map(color => {
  const b = document.createElement("button");
  b.style.background = color;
  b.setAttribute("aria-label", "Colour " + color);
  b.onclick = () => tell("color:" + color);
  palette.append(b);
  return { color, b };
});
lead.onclick = () => tell(state?.recording ? "stop" : state?.starting ? "cancel" : "record");
mic.onclick = () => tell("mic");
button("close").onclick = () => tell("closeToolbar");

function level(db: number, label: string) {
  const value = Math.max(-60, Math.min(0, db));
  bar.style.clipPath = "inset(0 " + (-value / 60 * 100) + "% 0 0)";
  bar.setAttribute("aria-valuenow", String(value));
  output.value = label;
  output.classList.toggle("quiet", !!state?.microphone && performance.now() - lastSignal > 2000);
}
function refresh() {
  if (!state) return;
  const { recording, starting, microphone } = state;
  lead.textContent = recording ? "■ Stop " + clock(Math.max(0, Math.floor((Date.now() - recording) / 1000))) :
    starting ? "Cancel · " + starting : "● Record";
  if (!microphone) level(-60, "Mic off");
  else if (performance.now() - lastSample > 1500) level(-60, "No input");
}
window.__saturnEvent = (name, data) => {
  if (name === "level" && state?.microphone && typeof data === "number") {
    lastSample = performance.now();
    if (data > -60) lastSignal = lastSample;
    level(data, lastSample - lastSignal > 2000 ? "No signal" : data + " dB");
  }
  if (name === "preview") {
    const img = document.querySelector("img")!;
    img.hidden = !data;
    if (data) img.src = String(data);
    else img.removeAttribute("src");
    button("preview").setAttribute("aria-pressed", String(!!data));
    return;
  }
  if (name !== "toolbar") return;
  const next = data as ToolbarState;
  if (next.microphone && !state?.microphone) {
    lastSignal = lastSample = performance.now();
    level(-60, "Checking…");
  }
  state = next;
  button("preview").disabled = !state.recording;
  button("preview").title = "Toggle live preview · " + state.target;
  lead.disabled = state.busy && !state.starting && !state.recording;
  lead.classList.toggle("live", !!state.recording);
  mic.disabled = button("close").disabled = !!state.recording || state.busy;
  mic.setAttribute("aria-pressed", String(state.microphone));
  mic.title = "Monitor and record the default microphone";
  for (const {id,b} of tools) b.setAttribute("aria-pressed", String(state.tool === id));
  for (const {color,b} of swatches) b.setAttribute("aria-pressed", String(state.color === color));
  hint();
  refresh();
};
setInterval(refresh, 250);

function hint(text?:string) {
  document.querySelector("small")!.textContent = text || (state?.tool && state.tool !== "interact" ? "Esc · Interact" : state?.chat ? "Stop sends to chat" : "Terminal");
}
window.addEventListener("keydown", e => {
  const key = e.key.toUpperCase();
  const tool = drawTools.find(t => t.key === key);
  if (key === "ESCAPE") tell("interact");
  else if (e.ctrlKey && key === "Z") tell("undo");
  else if (!e.ctrlKey && key === "C") tell("clear");
  else if (!e.ctrlKey && tool) tell("tool:" + tool.id);
});
button("preview").onclick = () => tell("preview");
