import excalifontUrl from "../assets/excalifont/Excalifont-Regular.woff2?url";

export type AnnotationTool =
  | "comment"
  | "select"
  | "pen"
  | "highlight"
  | "arrow"
  | "line"
  | "rect"
  | "ellipse"
  | "cover"
  | "text"
  | "eraser";

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface MarkBase {
  id: number;
  color: string;
  width: number;
}

export interface InkMark extends MarkBase {
  kind: "pen" | "highlight";
  points: Point[];
}

export interface LineMark extends MarkBase {
  kind: "arrow" | "line";
  from: Point;
  to: Point;
}

export interface BoxMark extends MarkBase {
  kind: "rect" | "ellipse" | "cover";
  box: Rect;
}

export interface TextMark extends MarkBase {
  kind: "text";
  text: string;
  at: Point;
  size: number;
}

export type Mark = InkMark | LineMark | BoxMark | TextMark;

export interface RegionComment {
  id: number;
  box: Rect;
  note: string;
  selector?: string;
  html?: string;
  css?: Record<string, string>;
  url?: string;
  title?: string;
}

export const PALETTE = [
  "#ef4444",
  "#f59e0b",
  "#22c55e",
  "#3b82f6",
  "#a855f7",
  "#ec4899",
  "#ffffff",
  "#141414",
] as const;

export const PEN_WIDTHS = [2.5, 4.5, 8] as const;
export const HIGHLIGHT_WIDTHS = [12, 20, 32] as const;
export const TEXT_SIZES = [16, 24, 36] as const;
export const ERASER_RADII = [6, 12, 20, 32, 48] as const;

export const HAND_FONT_FAMILY = "SaturnExcalifont";
const UI_FONT = '"DM Sans", "Helvetica Neue", system-ui, sans-serif';
export const HAND_FONT = `"${HAND_FONT_FAMILY}", ${UI_FONT}`;

let fontPromise: Promise<boolean> | null = null;
let fontBase64Promise: Promise<string | null> | null = null;

export function loadHandFont(): Promise<boolean> {
  if (fontPromise) return fontPromise;
  fontPromise = fetch(excalifontUrl)
    .then((r) => (r.ok ? r.arrayBuffer() : null))
    .then(async (buf) => {
      if (!buf || typeof FontFace === "undefined") return false;
      const face = new FontFace(HAND_FONT_FAMILY, buf);
      await face.load();
      document.fonts.add(face);
      return true;
    })
    .catch(() => false);
  return fontPromise;
}

export function loadHandFontBase64(): Promise<string | null> {
  if (fontBase64Promise) return fontBase64Promise;
  fontBase64Promise = fetch(excalifontUrl)
    .then((r) => (r.ok ? r.arrayBuffer() : null))
    .then((buf) => {
      if (!buf) return null;
      const view = new Uint8Array(buf);
      let binary = "";
      for (let i = 0; i < view.length; i += 0x8000) {
        binary += String.fromCharCode(...view.subarray(i, i + 0x8000));
      }
      return btoa(binary);
    })
    .catch(() => null);
  return fontBase64Promise;
}

export function boxFromPoints(a: Point, b: Point, constrain = false): Rect {
  let dx = b.x - a.x;
  let dy = b.y - a.y;
  if (constrain) {
    const s = Math.max(Math.abs(dx), Math.abs(dy));
    dx = Math.sign(dx || 1) * s;
    dy = Math.sign(dy || 1) * s;
  }
  return {
    x: dx < 0 ? a.x + dx : a.x,
    y: dy < 0 ? a.y + dy : a.y,
    width: Math.abs(dx),
    height: Math.abs(dy),
  };
}

export function textOutline(color: string): string {
  const hex = color.replace("#", "");
  if (hex.length !== 6) return "rgba(255,255,255,0.9)";
  const v = Number.parseInt(hex, 16);
  const lum = (0.299 * ((v >> 16) & 255) + 0.587 * ((v >> 8) & 255) + 0.114 * (v & 255)) / 255;
  return lum > 0.6 ? "rgba(0,0,0,0.72)" : "rgba(255,255,255,0.92)";
}

export function markBounds(m: Mark): Rect {
  switch (m.kind) {
    case "pen":
    case "highlight": {
      if (!m.points.length) return { x: 0, y: 0, width: 0, height: 0 };
      let minX = Infinity;
      let minY = Infinity;
      let maxX = -Infinity;
      let maxY = -Infinity;
      for (const pt of m.points) {
        if (pt.x < minX) minX = pt.x;
        if (pt.y < minY) minY = pt.y;
        if (pt.x > maxX) maxX = pt.x;
        if (pt.y > maxY) maxY = pt.y;
      }
      const pad = m.width * 0.5;
      return { x: minX - pad, y: minY - pad, width: maxX - minX + m.width, height: maxY - minY + m.width };
    }
    case "arrow":
    case "line": {
      const x = Math.min(m.from.x, m.to.x);
      const y = Math.min(m.from.y, m.to.y);
      return { x, y, width: Math.max(4, Math.abs(m.to.x - m.from.x)), height: Math.max(4, Math.abs(m.to.y - m.from.y)) };
    }
    case "text": {
      const lines = (m.text || " ").split("\n");
      const maxLen = Math.max(...lines.map((l) => l.length), 1);
      const w = Math.max(m.size * 2, maxLen * m.size * 0.58);
      const h = lines.length * m.size * 1.25;
      return { x: m.at.x, y: m.at.y, width: w, height: h };
    }
    case "rect":
    case "ellipse":
    case "cover":
      return { ...m.box };
  }
}

function distToSegment(p: Point, a: Point, b: Point): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) return Math.hypot(p.x - a.x, p.y - a.y);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

export function hitTestMark(m: Mark, pt: Point, margin = 8): boolean {
  switch (m.kind) {
    case "pen":
    case "highlight": {
      const r = m.width * 0.5 + margin;
      for (let i = 0; i < m.points.length; i++) {
        const a = m.points[i];
        const b = m.points[i + 1] ?? a;
        if (distToSegment(pt, a, b) <= r) return true;
      }
      return false;
    }
    case "arrow":
    case "line":
      return distToSegment(pt, m.from, m.to) <= m.width * 0.5 + margin;
    case "cover":
    case "text": {
      const b = markBounds(m);
      return pt.x >= b.x - margin && pt.x <= b.x + b.width + margin && pt.y >= b.y - margin && pt.y <= b.y + b.height + margin;
    }
    case "rect": {
      const b = m.box;
      const inOuter = pt.x >= b.x - margin && pt.x <= b.x + b.width + margin && pt.y >= b.y - margin && pt.y <= b.y + b.height + margin;
      const inInner =
        b.width > margin * 2 &&
        b.height > margin * 2 &&
        pt.x >= b.x + margin &&
        pt.x <= b.x + b.width - margin &&
        pt.y >= b.y + margin &&
        pt.y <= b.y + b.height - margin;
      return inOuter && !inInner;
    }
    case "ellipse": {
      const b = m.box;
      const rx = b.width / 2;
      const ry = b.height / 2;
      if (rx <= 0 || ry <= 0) return false;
      const cx = b.x + rx;
      const cy = b.y + ry;
      const outer = ((pt.x - cx) / (rx + margin)) ** 2 + ((pt.y - cy) / (ry + margin)) ** 2;
      const innerRx = Math.max(1, rx - margin);
      const innerRy = Math.max(1, ry - margin);
      const inner = ((pt.x - cx) / innerRx) ** 2 + ((pt.y - cy) / innerRy) ** 2;
      return outer <= 1 && (rx <= margin || ry <= margin || inner >= 1);
    }
  }
}

export function translateMark(m: Mark, dx: number, dy: number): Mark {
  switch (m.kind) {
    case "pen":
    case "highlight":
      return { ...m, points: m.points.map((p) => ({ x: p.x + dx, y: p.y + dy })) };
    case "arrow":
    case "line":
      return { ...m, from: { x: m.from.x + dx, y: m.from.y + dy }, to: { x: m.to.x + dx, y: m.to.y + dy } };
    case "text":
      return { ...m, at: { x: m.at.x + dx, y: m.at.y + dy } };
    case "rect":
    case "ellipse":
    case "cover":
      return { ...m, box: { ...m.box, x: m.box.x + dx, y: m.box.y + dy } };
  }
}

export type ResizeCorner = "nw" | "ne" | "sw" | "se";

export function resizeMarkByCorner(m: Mark, corner: ResizeCorner, to: Point): Mark {
  switch (m.kind) {
    case "arrow":
    case "line":
      return corner === "nw" || corner === "sw" ? { ...m, from: to } : { ...m, to };
    case "text": {
      const b = markBounds(m);
      const scale = Math.max(0.5, Math.min(4, Math.hypot(to.x - b.x, to.y - b.y) / Math.max(24, Math.hypot(b.width, b.height))));
      return { ...m, size: Math.max(12, Math.min(96, Math.round(m.size * scale))) };
    }
    case "pen":
    case "highlight": {
      const b = markBounds(m);
      if (b.width < 2 || b.height < 2) return m;
      const anchorX = corner === "nw" || corner === "sw" ? b.x + b.width : b.x;
      const anchorY = corner === "nw" || corner === "ne" ? b.y + b.height : b.y;
      const newW = Math.max(8, Math.abs(to.x - anchorX));
      const newH = Math.max(8, Math.abs(to.y - anchorY));
      const sx = newW / b.width;
      const sy = newH / b.height;
      const newX = Math.min(anchorX, to.x);
      const newY = Math.min(anchorY, to.y);
      return {
        ...m,
        points: m.points.map((pt) => ({
          x: newX + (pt.x - b.x) * sx,
          y: newY + (pt.y - b.y) * sy,
        })),
      };
    }
    case "rect":
    case "ellipse":
    case "cover": {
      const b = m.box;
      const anchorX = corner === "nw" || corner === "sw" ? b.x + b.width : b.x;
      const anchorY = corner === "nw" || corner === "ne" ? b.y + b.height : b.y;
      return { ...m, box: boxFromPoints({ x: anchorX, y: anchorY }, to) };
    }
  }
}

/**
 * Partial-stroke eraser: removes only the points within `radius` of `at`, splitting a pen/highlight
 * stroke into surviving sub-strokes, and removes any hit shape/line/text mark.
 */
export function eraseAtPoint(marks: Mark[], at: Point, radius: number, nextId: () => number): { marks: Mark[]; changed: boolean } {
  let changed = false;
  const out: Mark[] = [];
  for (const m of marks) {
    if (m.kind === "pen" || m.kind === "highlight") {
      const hitRadius = radius + m.width * 0.4;
      let anyRemoved = false;
      const runs: Point[][] = [];
      let cur: Point[] = [];
      for (let i = 0; i < m.points.length; i++) {
        const pt = m.points[i];
        const hit = Math.hypot(pt.x - at.x, pt.y - at.y) <= hitRadius;
        if (hit) {
          anyRemoved = true;
          if (cur.length >= 2) runs.push(cur);
          cur = [];
        } else {
          cur.push(pt);
        }
      }
      if (cur.length >= 2) runs.push(cur);
      if (!anyRemoved) {
        out.push(m);
      } else {
        changed = true;
        for (const run of runs) {
          out.push({ ...m, id: nextId(), points: run });
        }
      }
    } else if (hitTestMark(m, at, radius)) {
      changed = true;
    } else {
      out.push(m);
    }
  }
  return { marks: out, changed };
}

export function renderMarkOnCanvas(ctx: CanvasRenderingContext2D, m: Mark, scale = 1): void {
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (m.kind === "pen" || m.kind === "highlight") {
    if (m.points.length < 1) {
      ctx.restore();
      return;
    }
    ctx.strokeStyle = m.color;
    ctx.lineWidth = m.width * scale;
    if (m.kind === "highlight") ctx.globalAlpha = 0.38;
    ctx.beginPath();
    ctx.moveTo(m.points[0].x, m.points[0].y);
    for (let i = 1; i < m.points.length; i++) {
      const prev = m.points[i - 1];
      const cur = m.points[i];
      ctx.quadraticCurveTo(prev.x, prev.y, (prev.x + cur.x) / 2, (prev.y + cur.y) / 2);
    }
    const last = m.points[m.points.length - 1];
    ctx.lineTo(last.x, last.y);
    ctx.stroke();
  } else if (m.kind === "line" || m.kind === "arrow") {
    ctx.strokeStyle = m.color;
    ctx.lineWidth = m.width * scale;
    ctx.beginPath();
    ctx.moveTo(m.from.x, m.from.y);
    ctx.lineTo(m.to.x, m.to.y);
    ctx.stroke();
    if (m.kind === "arrow") {
      const angle = Math.atan2(m.to.y - m.from.y, m.to.x - m.from.x);
      const head = Math.max(12 * scale, m.width * scale * 3.8);
      ctx.beginPath();
      ctx.moveTo(m.to.x - head * Math.cos(angle - Math.PI / 6), m.to.y - head * Math.sin(angle - Math.PI / 6));
      ctx.lineTo(m.to.x, m.to.y);
      ctx.lineTo(m.to.x - head * Math.cos(angle + Math.PI / 6), m.to.y - head * Math.sin(angle + Math.PI / 6));
      ctx.stroke();
    }
  } else if (m.kind === "rect") {
    ctx.strokeStyle = m.color;
    ctx.lineWidth = m.width * scale;
    ctx.strokeRect(m.box.x, m.box.y, m.box.width, m.box.height);
  } else if (m.kind === "ellipse") {
    ctx.strokeStyle = m.color;
    ctx.lineWidth = m.width * scale;
    ctx.beginPath();
    ctx.ellipse(
      m.box.x + m.box.width / 2,
      m.box.y + m.box.height / 2,
      Math.max(1, m.box.width / 2),
      Math.max(1, m.box.height / 2),
      0,
      0,
      Math.PI * 2,
    );
    ctx.stroke();
  } else if (m.kind === "cover") {
    ctx.fillStyle = m.color === "#ffffff" ? "#141414" : m.color;
    ctx.fillRect(m.box.x, m.box.y, m.box.width, m.box.height);
  } else if (m.kind === "text") {
    const px = m.size * scale;
    ctx.font = `400 ${px}px ${HAND_FONT}`;
    ctx.textBaseline = "top";
    ctx.lineWidth = Math.max(2, px / 6);
    ctx.strokeStyle = textOutline(m.color);
    ctx.fillStyle = m.color;
    const lines = m.text.split("\n");
    lines.forEach((line, i) => {
      const y = m.at.y + i * px * 1.25;
      ctx.strokeText(line, m.at.x, y);
      ctx.fillText(line, m.at.x, y);
    });
  }
  ctx.restore();
}

export function renderCommentPinOnCanvas(ctx: CanvasRenderingContext2D, c: RegionComment, index: number, scale = 1, active = false): void {
  ctx.save();
  const accent = "#7c3aed";
  if (c.box.width > 4 || c.box.height > 4) {
    ctx.strokeStyle = accent;
    ctx.lineWidth = (active ? 2.5 : 2) * scale;
    ctx.fillStyle = "rgba(124, 58, 237, 0.10)";
    ctx.fillRect(c.box.x, c.box.y, c.box.width, c.box.height);
    ctx.strokeRect(c.box.x, c.box.y, c.box.width, c.box.height);
  }
  const r = 12 * scale;
  const cx = Math.max(r, Math.min(ctx.canvas.width - r, c.box.x));
  const cy = Math.max(r, Math.min(ctx.canvas.height - r, c.box.y));
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fillStyle = accent;
  ctx.fill();
  ctx.lineWidth = 2 * scale;
  ctx.strokeStyle = "#ffffff";
  ctx.stroke();
  ctx.fillStyle = "#ffffff";
  ctx.font = `700 ${Math.round(12 * scale)}px ${UI_FONT}`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(String(index + 1), cx, cy + 0.5 * scale);
  ctx.restore();
}

/** Persistent in-memory store so closing tools keeps your drawing until sent or cleared. */
export interface SavedAnnotationState {
  marks: Mark[];
  comments: RegionComment[];
}

const savedDrawings = new Map<string, SavedAnnotationState>();

export function readSavedDrawing(key: string): SavedAnnotationState | undefined {
  const s = savedDrawings.get(key);
  return s ? { marks: structuredClone(s.marks), comments: structuredClone(s.comments) } : undefined;
}

export function writeSavedDrawing(key: string, state: SavedAnnotationState): void {
  if (!state.marks.length && !state.comments.length) savedDrawings.delete(key);
  else savedDrawings.set(key, { marks: structuredClone(state.marks), comments: structuredClone(state.comments) });
}

export function clearSavedDrawing(key: string): void {
  savedDrawings.delete(key);
}
