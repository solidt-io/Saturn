// The see-through window Saturn lays over a window you capture. The bar in Saturn's main window sends it the tool to
// draw with; what you draw shows in screenshots and recordings, the frame and hint don't.

type Tool = "pen" | "arrow" | "box" | "highlight";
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
  ctx.lineWidth = s.width;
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

function redraw(): void {
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  const r = devicePixelRatio || 1;
  ctx.setTransform(r, 0, 0, r, 0, 0);
  for (const s of strokes) paint(s);
  if (current) paint(current);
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
  if (!drawing() || e.button !== 0) return;
  canvas.setPointerCapture(e.pointerId);
  current = { ...pen, points: [[e.clientX, e.clientY]] };
  redraw();
});
canvas.addEventListener("pointermove", (e) => {
  if (!current) return;
  if (current.tool === "pen" || current.tool === "highlight") current.points.push([e.clientX, e.clientY]);
  else current.points[1] = [e.clientX, e.clientY];
  redraw();
});
const finish = () => {
  if (!current) return;
  const stroke = current;
  strokes.push(stroke);
  tell("stroke");
  if (stroke.tool === "highlight") {
    setTimeout(() => {
      const index = strokes.indexOf(stroke);
      if (index < 0) return;
      strokes.splice(index, 1);
      redraw();
    }, 10_000);
  }
  current = null;
  redraw();
};
canvas.addEventListener("pointerup", finish);
canvas.addEventListener("pointercancel", finish);

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") tell("escape");
  else if (e.ctrlKey && e.altKey && e.code === "KeyR" && !e.repeat) tell("stop");
  else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
    strokes.pop();
    redraw();
  } else return;
  e.preventDefault();
});

const tools = document.querySelector<HTMLElement>(".tools")!;
const choices = tools.querySelectorAll<HTMLButtonElement>("[data-tool]");
function reflectTool() {
  choices.forEach(button => button.setAttribute("aria-pressed", String(button.dataset.tool === pen.tool)));
}
choices.forEach(button => button.addEventListener("click", () => {
  pen.tool = button.dataset.tool as Tool;
  reflectTool();
  tell("tool:" + pen.tool);
}));
document.querySelector("#undo")!.addEventListener("click", () => window.__overlay?.({cmd:"undo"}));
document.querySelector("#clear")!.addEventListener("click", () => window.__overlay?.({cmd:"clear"}));
document.querySelector("#interact")!.addEventListener("click", () => tell("escape"));
document.querySelector("#stop")!.addEventListener("click", () => tell("stop"));
window.addEventListener("pointermove", e => {
  if (current || !drawing() || !document.body.classList.contains("recording")) return;
  document.body.classList.toggle("reveal", e.clientY >= innerHeight - 60 || tools.contains(e.target as Node));
});
window.__overlay = (c) => {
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
  if (c.cmd === "clear") strokes.length = 0;
  if (c.cmd === "undo") strokes.pop();
  redraw();
};

addEventListener("resize", fit);
fit();
tell("ready");

export {};
