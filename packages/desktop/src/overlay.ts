// The see-through window Saturn lays over a window you capture. The bar in Saturn's main window sends it the tool to
// draw with; what you draw shows in screenshots and recordings, the frame and hint don't.

import { drawTools, type DrawTool as Tool } from "./drawTools.ts";
interface Stroke {
  tool: Tool;
  color: string;
  width: number;
  points: [number, number][];
}
interface Command {
  draw?: boolean;
  tool?: Tool;
  color?: string;
  width?: number;
  bare?: boolean;
  recording?: boolean;
  cmd?: "clear" | "undo";
  captured?: number;
}

declare global {
  interface Window {
    ipc?: { postMessage(message: string): void };
    __overlay?: (c: Command) => void;
  }
}

const canvas = document.querySelector("canvas")!;
const ctx = canvas.getContext("2d")!;
const strokes: Stroke[] = [];
const pen = { tool: "pen" as Tool, color: "#ff3b30", width: 4 };
let current: Stroke | null = null;

function arrowHead(s: Stroke, [x0, y0]: [number, number], [x1, y1]: [number, number]): void {
  const a = Math.atan2(y1 - y0, x1 - x0);
  const len = 10 + s.width * 2.5;
  ctx.beginPath();
  ctx.moveTo(x1, y1);
  ctx.lineTo(x1 - len * Math.cos(a - 0.45), y1 - len * Math.sin(a - 0.45));
  ctx.moveTo(x1, y1);
  ctx.lineTo(x1 - len * Math.cos(a + 0.45), y1 - len * Math.sin(a + 0.45));
  ctx.stroke();
}

function paint(s: Stroke): void {
  const p = s.points;
  if (!p.length) return;
  ctx.strokeStyle = s.color;
  const marker = s.tool === "highlight" || s.tool === "temporary";
  ctx.globalCompositeOperation = s.tool === "eraser" ? "destination-out" : "source-over";
  ctx.globalAlpha = marker ? 0.4 : 1;
  ctx.lineWidth = s.tool === "eraser" ? Math.max(28, s.width * 6) : marker ? Math.max(16, s.width * 4) : s.width;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  const first = p[0]!;
  const last = p[p.length - 1]!;
  ctx.beginPath();
  if (s.tool === "box") {
    ctx.rect(first[0], first[1], last[0] - first[0], last[1] - first[1]);
    ctx.stroke();
    return;
  }
  if (s.tool === "arrow") {
    ctx.moveTo(...first);
    ctx.lineTo(...last);
    ctx.stroke();
    if (Math.hypot(last[0] - first[0], last[1] - first[1]) > 4) arrowHead(s, first, last);
    return;
  }
  ctx.moveTo(...first);
  for (const q of p.slice(1)) ctx.lineTo(...q);
  if (p.length === 1) ctx.lineTo(first[0] + 0.1, first[1]);
  ctx.stroke();
}

// Keep the just-completed canvas visible until the compositor has captured it.
// Input still updates the drawing model, including an immediate clear or undo.
let sequence = 0;
let capturing = 0;
const waiting: { id: number; strokes: Stroke[] }[] = [];
function captureCompleted() {
  const next = waiting.shift();
  document.body.classList.toggle("capturing", !!next);
  if (!next) return redraw();
  render(next.strokes);
  capturing = next.id;
  window.ipc?.postMessage(JSON.stringify({ event: "stroke", id: next.id }));
  setTimeout(() => release(next.id), 1000);
}
function release(id: number) {
  if (capturing !== id) return;
  capturing = 0;
  captureCompleted();
}
function redraw(): void {
  if (!capturing) render(strokes, current);
}
function render(lines: Stroke[], preview?: Stroke | null): void {
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  const r = devicePixelRatio || 1;
  ctx.setTransform(r, 0, 0, r, 0, 0);
  for (const s of lines) paint(s);
  if (preview) paint(preview);
}

function fit(): void {
  const r = devicePixelRatio || 1;
  canvas.width = Math.round(innerWidth * r);
  canvas.height = Math.round(innerHeight * r);
  canvas.style.width = `${innerWidth}px`;
  canvas.style.height = `${innerHeight}px`;
  redraw();
}

const drawing = () => document.body.classList.contains("draw");
const tell = (event: string) => window.ipc?.postMessage(JSON.stringify({ event }));

canvas.addEventListener("pointerdown", (e) => {
  if (!drawing() || current || (e.button !== 0 && e.button !== 1)) return;
  canvas.setPointerCapture(e.pointerId);
  current = { ...pen, points: [[e.clientX, e.clientY]] };
  redraw();
});
function extend(e: PointerEvent) {
  if (!current) return;
  const last = current.points.at(-1);
  if (last && last[0] === e.clientX && last[1] === e.clientY) return;
  if (current.tool !== "arrow" && current.tool !== "box") current.points.push([e.clientX, e.clientY]);
  else current.points[1] = [e.clientX, e.clientY];
}
canvas.addEventListener("pointermove", (e) => {
  if (!current) return;
  for (const point of e.getCoalescedEvents?.() ?? []) extend(point);
  extend(e);
  redraw();
});
const finish = (e: PointerEvent) => {
  if (!current) return;
  extend(e);
  const stroke = current;
  strokes.push(stroke);
  if (stroke.tool === "temporary") {
    setTimeout(() => {
      const index = strokes.indexOf(stroke);
      if (index < 0) return;
      strokes.splice(index, 1);
      redraw();
    }, 10_000);
  }
  current = null;
  if (stroke.tool !== "eraser" && window.ipc && document.body.classList.contains("recording")) {
    waiting.push({ id: ++sequence, strokes: strokes.slice() });
    if (!capturing) captureCompleted();
  } else {
    redraw();
    if (stroke.tool !== "eraser") tell("stroke");
  }
};
canvas.addEventListener("pointerup", finish);
canvas.addEventListener("pointercancel", () => {
  current = null;
  redraw();
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") tell("escape");
  else if (e.ctrlKey && e.altKey && e.code === "KeyR" && !e.repeat) tell("stop");
  else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
    window.__overlay?.({ cmd: "undo" });
  } else if (!e.ctrlKey && !e.metaKey && !e.altKey && !e.repeat) {
    const key = e.key.toUpperCase();
    const tool = drawTools.find(t => t.key === key);
    if (tool) selectTool(tool.id);
    else if (key === "C") window.__overlay?.({ cmd: "clear" });
    else return;
  } else return;
  e.preventDefault();
});

const tools = document.querySelector<HTMLElement>(".tools")!;
function selectTool(tool: Tool) {
  pen.tool = tool;
  reflectTool();
  tell("tool:" + tool);
}
const choices = drawTools.map(({ id, label, key }) => {
  const button = document.createElement("button");
  button.dataset.tool = id;
  button.textContent = id === "temporary" ? "10s" : label;
  button.title = `${label} (${key})`;
  button.setAttribute("aria-label", label);
  button.addEventListener("click", () => selectTool(id));
  tools.insertBefore(button, document.querySelector("#undo"));
  return button;
});
function reflectTool() {
  choices.forEach(button => button.setAttribute("aria-pressed", String(button.dataset.tool === pen.tool)));
}
document.querySelector("#undo")!.addEventListener("click", () => window.__overlay?.({cmd:"undo"}));
document.querySelector("#clear")!.addEventListener("click", () => window.__overlay?.({cmd:"clear"}));
document.querySelector("#interact")!.addEventListener("click", () => tell("escape"));
document.querySelector("#stop")!.addEventListener("click", () => tell("stop"));
window.addEventListener("pointermove", e => {
  if (current || !drawing() || !document.body.classList.contains("recording")) return;
  document.body.classList.toggle("reveal", e.clientY >= innerHeight - 60 || tools.contains(e.target as Node));
});
window.__overlay = (c) => {
  if (c.captured !== undefined) return release(c.captured);
  if (c.recording !== undefined) {
    document.body.classList.toggle("recording", c.recording);
    document.body.classList.remove("reveal");
  }
  if (c.draw !== undefined) document.body.classList.toggle("draw", c.draw);
  if (c.bare !== undefined) document.body.classList.toggle("bare", c.bare);
  if (c.tool) pen.tool = c.tool;
  reflectTool();
  if (c.color) pen.color = c.color;
  if (c.width) pen.width = c.width;
  if (c.cmd === "clear" || c.draw === false || c.cmd === "undo") current = null;
  if (c.cmd === "clear") strokes.length = 0;
  if (c.cmd === "undo") strokes.pop();
  redraw();
};

addEventListener("resize", fit);
fit();
tell("ready");

export {};
