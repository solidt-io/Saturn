// Live in-page vector annotation & commenting overlay for Saturn's WebContentsView.
// Runs in a closed shadow root top-layer popover; coordinates are anchored in document space so
// all drawings, highlights, cover-ups, handwritten labels and numbered comment pins move with scroll.
(() => {
  if (window.__saturnAnnotate) return;
  const post = (m) => window.ipc?.postMessage(JSON.stringify(m));
  const NS = "http://www.w3.org/2000/svg";

  const host = document.createElement("div");
  host.setAttribute("popover", "manual");
  host.style.cssText =
    "all:initial!important;position:fixed!important;inset:0!important;width:100%!important;height:100%!important;margin:0!important;padding:0!important;border:0!important;background:none!important;overflow:hidden!important;pointer-events:none!important;z-index:2147483647!important;";
  const shadow = host.attachShadow({ mode: "closed" });

  const styleEl = document.createElement("style");
  styleEl.textContent = `
    .layer { position: fixed; inset: 0; pointer-events: none; }
    .layer.active { pointer-events: auto; }
    .layer.tool-comment { cursor: crosshair; }
    .layer.tool-select { cursor: default; }
    .layer.tool-pen, .layer.tool-highlight, .layer.tool-arrow, .layer.tool-line, .layer.tool-rect, .layer.tool-ellipse, .layer.tool-cover { cursor: crosshair; }
    .layer.tool-text { cursor: text; }
    .layer.tool-eraser { cursor: cell; }
    svg { width: 100%; height: 100%; display: block; overflow: visible; }
    .pin-pop {
      position: fixed;
      z-index: 20;
      width: 260px;
      background: #16171a;
      color: #f0f0f1;
      border: 1px solid #323438;
      border-radius: 10px;
      padding: 8px;
      box-shadow: 0 12px 32px rgba(0,0,0,0.45);
      font: 12.5px/1.4 "DM Sans", system-ui, -apple-system, sans-serif;
      pointer-events: auto;
    }
    .pin-pop-head { display: flex; align-items: center; gap: 6px; margin-bottom: 6px; }
    .pin-badge { background: #7c3aed; color: #fff; font-weight: 700; font-size: 11px; border-radius: 999px; padding: 1px 7px; }
    .pin-sel { color: #96989c; font: 11px ui-monospace, monospace; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
    .pin-pop textarea {
      width: 100%; box-sizing: border-box; resize: vertical; min-height: 54px;
      background: #0c0d0f; color: #f0f0f1; border: 1px solid #323438; border-radius: 7px;
      padding: 6px 8px; font: inherit; outline: none;
    }
    .pin-pop textarea:focus { border-color: #7c3aed; }
    .pin-pop-foot { display: flex; justify-content: space-between; align-items: center; margin-top: 6px; gap: 6px; }
    .pin-btn {
      background: #232427; color: #f0f0f1; border: 1px solid #323438; border-radius: 6px;
      padding: 4px 9px; font: 500 11.5px/1.2 inherit; cursor: pointer;
    }
    .pin-btn:hover { background: #2f3134; }
    .pin-btn.primary { background: #7c3aed; border-color: #7c3aed; color: #fff; }
    .pin-btn.danger { color: #f08a83; }
    .text-pop {
      position: fixed; z-index: 20; min-width: 120px; background: rgba(12,13,15,0.85);
      border: 1px solid #3b82f6; border-radius: 6px; padding: 4px 7px; outline: none;
      font-family: "SaturnExcalifont", "DM Sans", system-ui, sans-serif; resize: none; pointer-events: auto;
    }
  `;
  shadow.appendChild(styleEl);

  const layer = document.createElement("div");
  layer.className = "layer";
  const svg = document.createElementNS(NS, "svg");
  const worldG = document.createElementNS(NS, "g");
  const hoverG = document.createElementNS(NS, "g");
  const selG = document.createElementNS(NS, "g");
  svg.append(worldG, hoverG, selG);
  layer.appendChild(svg);
  shadow.appendChild(layer);

  let active = false;
  let tool = "comment";
  let color = "#ef4444";
  let sizeIdx = 1;
  let eraserIdx = 2;
  const PEN_W = [2.5, 4.5, 8];
  const HI_W = [12, 20, 32];
  const TXT_S = [16, 24, 36];
  const ERASE_R = [6, 12, 20, 32, 48];

  let seq = 1;
  const nextId = () => ++seq;
  let history = [{ marks: [], comments: [] }];
  let histIdx = 0;
  let selectedId = null;
  let openCommentId = null;
  let hoverEl = null;
  let draftMark = null;
  let draftRegion = null;
  let drag = null;
  let pointerId = null;
  let popEl = null;
  let textEl = null;

  const cur = () => history[histIdx];
  const esc = (s) => (window.CSS?.escape ? CSS.escape(s) : s.replace(/[^\w-]/g, "\\$&"));

  function ensureMounted() {
    if (!host.isConnected && document.documentElement) document.documentElement.appendChild(host);
    try {
      if (!host.matches(":popover-open")) host.showPopover();
    } catch {}
  }

  function syncScroll() {
    worldG.setAttribute("transform", `translate(${-window.scrollX}, ${-window.scrollY})`);
    if (popEl && openCommentId != null) positionPopover();
  }
  window.addEventListener("scroll", syncScroll, { passive: true, capture: true });
  window.addEventListener("resize", syncScroll, { passive: true });

  function emitCounts() {
    const s = cur();
    post({
      event: "annotateState",
      active,
      tool,
      marks: s.marks.length,
      comments: s.comments.length,
      canUndo: histIdx > 0,
      canRedo: histIdx + 1 < history.length,
    });
  }

  function commit(marks, comments) {
    history = [...history.slice(0, histIdx + 1), { marks, comments }].slice(-80);
    histIdx = history.length - 1;
    render();
    emitCounts();
  }

  function describeEl(el) {
    if (!el || el.nodeType !== 1) return null;
    const part = (node) => {
      let s = node.localName;
      const cls = [...node.classList].filter((c) => /^[A-Za-z_][\w-]*$/.test(c) && c.length < 32).slice(0, 2);
      if (cls.length) s += cls.map((c) => "." + esc(c)).join("");
      return s;
    };
    const parts = [];
    for (let e = el; e && e.nodeType === 1 && parts.length < 6; e = e.parentElement) {
      if (e.id && document.querySelectorAll("#" + esc(e.id)).length === 1) {
        parts.unshift("#" + esc(e.id));
        break;
      }
      parts.unshift(part(e));
      if (e.localName === "body" || e.localName === "html") break;
      try {
        if (document.querySelectorAll(parts.join(" > ")).length === 1) break;
      } catch {}
    }
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const css = {};
    for (const k of ["display", "position", "width", "height", "padding", "margin", "background-color", "color", "font-size", "font-weight", "border-radius"]) {
      const v = cs.getPropertyValue(k);
      if (v && v.length < 120) css[k] = v;
    }
    const html = (el.outerHTML || "").replace(/<script[\s\S]*?<\/script>/gi, "").slice(0, 900);
    return {
      url: location.origin + location.pathname,
      title: document.title.slice(0, 160),
      selector: parts.join(" > ").slice(0, 320),
      tag: el.localName,
      html,
      css,
      rect: [r.left, r.top, r.width, r.height],
      size: [innerWidth, innerHeight],
    };
  }

  function svgEl(tag, attrs = {}) {
    const el = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
    return el;
  }

  function markBounds(m) {
    if (m.kind === "pen" || m.kind === "highlight") {
      let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
      for (const p of m.points) {
        if (p.x < minX) minX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.x > maxX) maxX = p.x;
        if (p.y > maxY) maxY = p.y;
      }
      return { x: minX - m.width / 2, y: minY - m.width / 2, width: maxX - minX + m.width, height: maxY - minY + m.width };
    }
    if (m.kind === "arrow" || m.kind === "line") {
      return { x: Math.min(m.from.x, m.to.x), y: Math.min(m.from.y, m.to.y), width: Math.max(4, Math.abs(m.to.x - m.from.x)), height: Math.max(4, Math.abs(m.to.y - m.from.y)) };
    }
    if (m.kind === "text") {
      const lines = (m.text || " ").split("\n");
      const w = Math.max(m.size * 2, Math.max(...lines.map((l) => l.length), 1) * m.size * 0.58);
      return { x: m.at.x, y: m.at.y, width: w, height: lines.length * m.size * 1.25 };
    }
    return { ...m.box };
  }

  function distSeg(p, a, b) {
    const dx = b.x - a.x, dy = b.y - a.y, l2 = dx * dx + dy * dy;
    if (!l2) return Math.hypot(p.x - a.x, p.y - a.y);
    const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / l2));
    return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
  }

  function hitMark(m, pt, margin = 8) {
    if (m.kind === "pen" || m.kind === "highlight") {
      const r = m.width * 0.5 + margin;
      for (let i = 0; i < m.points.length; i++) {
        if (distSeg(pt, m.points[i], m.points[i + 1] || m.points[i]) <= r) return true;
      }
      return false;
    }
    if (m.kind === "arrow" || m.kind === "line") return distSeg(pt, m.from, m.to) <= m.width * 0.5 + margin;
    const b = markBounds(m);
    if (m.kind === "cover" || m.kind === "text") {
      return pt.x >= b.x - margin && pt.x <= b.x + b.width + margin && pt.y >= b.y - margin && pt.y <= b.y + b.height + margin;
    }
    const out = pt.x >= b.x - margin && pt.x <= b.x + b.width + margin && pt.y >= b.y - margin && pt.y <= b.y + b.height + margin;
    const inn = b.width > margin * 2 && b.height > margin * 2 && pt.x >= b.x + margin && pt.x <= b.x + b.width - margin && pt.y >= b.y + margin && pt.y <= b.y + b.height - margin;
    return out && !inn;
  }

  function moveMark(m, dx, dy) {
    if (m.kind === "pen" || m.kind === "highlight") return { ...m, points: m.points.map((p) => ({ x: p.x + dx, y: p.y + dy })) };
    if (m.kind === "arrow" || m.kind === "line") return { ...m, from: { x: m.from.x + dx, y: m.from.y + dy }, to: { x: m.to.x + dx, y: m.to.y + dy } };
    if (m.kind === "text") return { ...m, at: { x: m.at.x + dx, y: m.at.y + dy } };
    return { ...m, box: { ...m.box, x: m.box.x + dx, y: m.box.y + dy } };
  }

  function boxBetween(a, b) {
    return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), width: Math.abs(b.x - a.x), height: Math.abs(b.y - a.y) };
  }

  function renderMarkSvg(m) {
    if (m.kind === "pen" || m.kind === "highlight") {
      if (m.points.length < 2) return null;
      let d = `M ${m.points[0].x} ${m.points[0].y}`;
      for (let i = 1; i < m.points.length; i++) {
        const prev = m.points[i - 1], p = m.points[i];
        d += ` Q ${prev.x} ${prev.y} ${(prev.x + p.x) / 2} ${(prev.y + p.y) / 2}`;
      }
      const last = m.points[m.points.length - 1];
      d += ` L ${last.x} ${last.y}`;
      return svgEl("path", {
        d,
        fill: "none",
        stroke: m.color,
        "stroke-width": m.width,
        "stroke-linecap": "round",
        "stroke-linejoin": "round",
        ...(m.kind === "highlight" ? { "stroke-opacity": "0.38" } : {}),
      });
    }
    if (m.kind === "line" || m.kind === "arrow") {
      const g = svgEl("g");
      g.appendChild(svgEl("line", { x1: m.from.x, y1: m.from.y, x2: m.to.x, y2: m.to.y, stroke: m.color, "stroke-width": m.width, "stroke-linecap": "round" }));
      if (m.kind === "arrow") {
        const a = Math.atan2(m.to.y - m.from.y, m.to.x - m.from.x);
        const h = Math.max(12, m.width * 3.8);
        const d = `M ${m.to.x - h * Math.cos(a - Math.PI / 6)} ${m.to.y - h * Math.sin(a - Math.PI / 6)} L ${m.to.x} ${m.to.y} L ${m.to.x - h * Math.cos(a + Math.PI / 6)} ${m.to.y - h * Math.sin(a + Math.PI / 6)}`;
        g.appendChild(svgEl("path", { d, fill: "none", stroke: m.color, "stroke-width": m.width, "stroke-linecap": "round", "stroke-linejoin": "round" }));
      }
      return g;
    }
    if (m.kind === "rect") {
      return svgEl("rect", { x: m.box.x, y: m.box.y, width: m.box.width, height: m.box.height, fill: "none", stroke: m.color, "stroke-width": m.width, rx: 3 });
    }
    if (m.kind === "ellipse") {
      return svgEl("ellipse", { cx: m.box.x + m.box.width / 2, cy: m.box.y + m.box.height / 2, rx: Math.max(1, m.box.width / 2), ry: Math.max(1, m.box.height / 2), fill: "none", stroke: m.color, "stroke-width": m.width });
    }
    if (m.kind === "cover") {
      return svgEl("rect", { x: m.box.x, y: m.box.y, width: m.box.width, height: m.box.height, fill: m.color === "#ffffff" ? "#141414" : m.color, rx: 2 });
    }
    if (m.kind === "text") {
      const g = svgEl("g");
      const lines = (m.text || "").split("\n");
      lines.forEach((line, idx) => {
        const y = m.at.y + m.size + idx * m.size * 1.25;
        const t = svgEl("text", {
          x: m.at.x,
          y,
          fill: m.color,
          stroke: "#ffffff",
          "stroke-width": Math.max(2, m.size / 6),
          "paint-order": "stroke",
          "font-size": m.size,
          "font-family": '"SaturnExcalifont", "DM Sans", system-ui, sans-serif',
        });
        t.textContent = line;
        g.appendChild(t);
      });
      return g;
    }
    return null;
  }

  function render(forCapture = false) {
    ensureMounted();
    syncScroll();
    worldG.innerHTML = "";
    hoverG.innerHTML = "";
    selG.innerHTML = "";

    const state = cur();
    const list = drag?.kind === "erase" ? drag.working : state.marks;
    for (const m of list) {
      const node = renderMarkSvg(m);
      if (node) worldG.appendChild(node);
    }
    if (!forCapture && draftMark) {
      const node = renderMarkSvg(draftMark);
      if (node) worldG.appendChild(node);
    }
    if (!forCapture && draftRegion) {
      const b = boxBetween(draftRegion.from, draftRegion.to);
      worldG.appendChild(svgEl("rect", { x: b.x, y: b.y, width: b.width, height: b.height, fill: "rgba(124,58,237,0.12)", stroke: "#7c3aed", "stroke-width": 2, "stroke-dasharray": "5 4", rx: 3 }));
    }

    state.comments.forEach((c, idx) => {
      if (c.box.width > 4 || c.box.height > 4) {
        worldG.appendChild(svgEl("rect", {
          x: c.box.x,
          y: c.box.y,
          width: c.box.width,
          height: c.box.height,
          fill: "rgba(124,58,237,0.09)",
          stroke: "#7c3aed",
          "stroke-width": !forCapture && c.id === openCommentId ? 2.5 : 2,
          rx: 4,
        }));
      }
      const g = svgEl("g");
      g.appendChild(svgEl("circle", { cx: c.box.x, cy: c.box.y, r: 12, fill: "#7c3aed", stroke: "#ffffff", "stroke-width": 2 }));
      const num = svgEl("text", {
        x: c.box.x,
        y: c.box.y + 4,
        "text-anchor": "middle",
        fill: "#ffffff",
        "font-size": 12,
        "font-weight": 700,
        "font-family": '"DM Sans", system-ui, sans-serif',
      });
      num.textContent = String(idx + 1);
      g.appendChild(num);
      worldG.appendChild(g);
    });

    if (!forCapture && active && tool === "comment" && hoverEl && !draftRegion) {
      const r = hoverEl.getBoundingClientRect();
      hoverG.appendChild(svgEl("rect", {
        x: r.left,
        y: r.top,
        width: r.width,
        height: r.height,
        fill: "rgba(124,58,237,0.08)",
        stroke: "#7c3aed",
        "stroke-width": 1.5,
        rx: 3,
      }));
    }

    if (!forCapture && active && selectedId != null) {
      const sel = list.find((m) => m.id === selectedId);
      if (sel) {
        const b = markBounds(sel);
        selG.setAttribute("transform", `translate(${-window.scrollX}, ${-window.scrollY})`);
        selG.appendChild(svgEl("rect", {
          x: b.x - 4,
          y: b.y - 4,
          width: b.width + 8,
          height: b.height + 8,
          fill: "none",
          stroke: "#3b82f6",
          "stroke-width": 1.5,
          "stroke-dasharray": "4 3",
        }));
      }
    }
  }

  function closePopover() {
    popEl?.remove();
    popEl = null;
    openCommentId = null;
    render();
  }

  function positionPopover() {
    if (!popEl || openCommentId == null) return;
    const c = cur().comments.find((x) => x.id === openCommentId);
    if (!c) return closePopover();
    const vx = c.box.x - window.scrollX;
    const vy = c.box.y - window.scrollY;
    const left = Math.max(10, Math.min(window.innerWidth - 274, vx + 18));
    const top = Math.max(10, Math.min(window.innerHeight - 150, vy + 14));
    popEl.style.left = left + "px";
    popEl.style.top = top + "px";
  }

  function openCommentPopover(id) {
    closePopover();
    const idx = cur().comments.findIndex((c) => c.id === id);
    if (idx < 0) return;
    openCommentId = id;
    const c = cur().comments[idx];
    popEl = document.createElement("div");
    popEl.className = "pin-pop";
    popEl.innerHTML = `
      <div class="pin-pop-head">
        <span class="pin-badge">#${idx + 1}</span>
        <span class="pin-sel">${(c.pick?.selector || "Region").replace(/</g, "&lt;")}</span>
      </div>
      <textarea placeholder="Say what you want here…"></textarea>
      <div class="pin-pop-foot">
        <button type="button" class="pin-btn danger" data-act="del">Delete</button>
        <button type="button" class="pin-btn primary" data-act="done">Save</button>
      </div>
    `;
    const ta = popEl.querySelector("textarea");
    ta.value = c.note || "";
    ta.addEventListener("input", () => {
      c.note = ta.value;
    });
    ta.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        closePopover();
      }
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        closePopover();
      }
    });
    popEl.querySelector('[data-act="del"]').addEventListener("click", () => {
      const next = cur().comments.filter((x) => x.id !== id);
      closePopover();
      commit(cur().marks, next);
    });
    popEl.querySelector('[data-act="done"]').addEventListener("click", () => closePopover());
    popEl.addEventListener("pointerdown", (e) => e.stopPropagation());
    shadow.appendChild(popEl);
    positionPopover();
    render();
    queueMicrotask(() => ta.focus());
  }

  function openTextEditor(docPt, existing) {
    textEl?.remove();
    const ta = document.createElement("textarea");
    ta.className = "text-pop";
    const px = existing ? existing.size : TXT_S[sizeIdx()];
    const col = existing ? existing.color : color;
    ta.style.left = Math.max(8, docPt.x - window.scrollX) + "px";
    ta.style.top = Math.max(8, docPt.y - window.scrollY) + "px";
    ta.style.color = col;
    ta.style.fontSize = px + "px";
    ta.rows = 1;
    ta.value = existing ? existing.text : "";
    const finish = () => {
      if (!ta.isConnected) return;
      const val = ta.value.trim();
      ta.remove();
      textEl = null;
      if (!val) {
        if (existing) commit(cur().marks.filter((m) => m.id !== existing.id), cur().comments);
        return;
      }
      if (existing) {
        commit(cur().marks.map((m) => (m.id === existing.id ? { ...m, text: val } : m)), cur().comments);
      } else {
        commit([...cur().marks, { id: nextId(), kind: "text", text: val, at: docPt, size: px, color: col, width: 2 }], cur().comments);
      }
    };
    ta.addEventListener("blur", finish);
    ta.addEventListener("pointerdown", (e) => e.stopPropagation());
    ta.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        finish();
      }
    });
    textEl = ta;
    shadow.appendChild(ta);
    queueMicrotask(() => ta.focus());
  }

  function pagePoint(e) {
    return { x: e.clientX + window.scrollX, y: e.clientY + window.scrollY };
  }

  function elementUnder(clientX, clientY) {
    layer.style.pointerEvents = "none";
    const el = document.elementFromPoint(clientX, clientY);
    layer.style.pointerEvents = active ? "auto" : "none";
    return el && el !== host && el !== document.documentElement && el !== document.body ? el : null;
  }

  function hitCommentPin(docPt) {
    return [...cur().comments].reverse().find((c) => Math.hypot(docPt.x - c.box.x, docPt.y - c.box.y) <= 16);
  }

  function eraseAt(marks, docPt, radius) {
    let changed = false;
    const out = [];
    for (const m of marks) {
      if (m.kind === "pen" || m.kind === "highlight") {
        const hr = radius + m.width * 0.4;
        let removed = false;
        const runs = [];
        let run = [];
        for (const p of m.points) {
          if (Math.hypot(p.x - docPt.x, p.y - docPt.y) <= hr) {
            removed = true;
            if (run.length >= 2) runs.push(run);
            run = [];
          } else {
            run.push(p);
          }
        }
        if (run.length >= 2) runs.push(run);
        if (!removed) out.push(m);
        else {
          changed = true;
          for (const pts of runs) out.push({ ...m, id: nextId(), points: pts });
        }
      } else if (hitMark(m, docPt, radius)) {
        changed = true;
      } else {
        out.push(m);
      }
    }
    return { marks: out, changed };
  }

  // Forward wheel events to the underlying page so you can scroll smoothly while annotating!
  layer.addEventListener(
    "wheel",
    (e) => {
      if (!active) return;
      window.scrollBy(e.deltaX, e.deltaY);
    },
    { passive: true },
  );

  layer.addEventListener("pointermove", (e) => {
    if (!active) return;
    if (pointerId === null && tool === "comment") {
      hoverEl = elementUnder(e.clientX, e.clientY);
      render();
      return;
    }
    if (pointerId !== e.pointerId) return;
    const pt = pagePoint(e);
    if (draftRegion) {
      draftRegion.to = pt;
      render();
      return;
    }
    if (drag) {
      if (drag.kind === "move") {
        const moved = moveMark(drag.orig, pt.x - drag.start.x, pt.y - drag.start.y);
        cur().marks = cur().marks.map((m) => (m.id === drag.id ? moved : m));
        render();
      } else if (drag.kind === "erase") {
        const res = eraseAt(drag.working, pt, ERASE_R[eraserIdx()]);
        if (res.changed) drag = { kind: "erase", changed: true, working: res.marks };
        render();
      }
      return;
    }
    if (!draftMark) return;
    if (draftMark.kind === "pen" || draftMark.kind === "highlight") {
      const prev = draftMark.points[draftMark.points.length - 1];
      if (!prev || Math.hypot(pt.x - prev.x, pt.y - prev.y) >= 2) draftMark.points.push(pt);
    } else if (draftMark.kind === "arrow" || draftMark.kind === "line") {
      draftMark.to = pt;
    } else {
      draftMark.box = boxBetween(draftMark._origin, pt);
    }
    render();
  });

  layer.addEventListener("pointerdown", (e) => {
    if (!active || e.button !== 0 || pointerId !== null) return;
    e.preventDefault();
    const pt = pagePoint(e);
    if (tool === "comment" || tool === "select") {
      const pin = hitCommentPin(pt);
      if (pin) {
        openCommentPopover(pin.id);
        return;
      }
    }
    closePopover();
    if (tool === "text") {
      const existing = [...cur().marks].reverse().find((m) => m.kind === "text" && hitMark(m, pt, 10));
      openTextEditor(existing ? existing.at : pt, existing);
      return;
    }
    pointerId = e.pointerId;
    layer.setPointerCapture(e.pointerId);

    if (tool === "comment") {
      draftRegion = { from: pt, to: pt, startClient: { x: e.clientX, y: e.clientY } };
      render();
      return;
    }
    if (tool === "select") {
      const hit = [...cur().marks].reverse().find((m) => hitMark(m, pt, 10));
      if (hit) {
        if (e.altKey) {
          const dup = { ...structuredClone(hit), id: nextId() };
          commit([...cur().marks, dup], cur().comments);
          selectedId = dup.id;
          drag = { kind: "move", id: dup.id, start: pt, orig: dup };
        } else {
          selectedId = hit.id;
          drag = { kind: "move", id: hit.id, start: pt, orig: hit };
        }
      } else {
        selectedId = null;
      }
      render();
      return;
    }
    if (tool === "eraser") {
      const res = eraseAt(cur().marks, pt, ERASE_R[eraserIdx()]);
      drag = { kind: "erase", changed: res.changed, working: res.marks };
      render();
      return;
    }
    selectedId = null;
    const id = nextId();
    if (tool === "pen" || tool === "highlight") {
      draftMark = { id, kind: tool, color, width: tool === "highlight" ? HI_W[sizeIdx()] : PEN_W[sizeIdx()], points: [pt] };
    } else if (tool === "arrow" || tool === "line") {
      draftMark = { id, kind: tool, color, width: PEN_W[sizeIdx()], from: pt, to: pt };
    } else {
      draftMark = { id, kind: tool, color: tool === "cover" ? "#141414" : color, width: PEN_W[sizeIdx()], box: { x: pt.x, y: pt.y, width: 0, height: 0 }, _origin: pt };
    }
    render();
  });

  layer.addEventListener("pointerup", (e) => {
    if (pointerId !== e.pointerId) return;
    pointerId = null;
    try { layer.releasePointerCapture(e.pointerId); } catch {}
    if (draftRegion) {
      const dr = draftRegion;
      draftRegion = null;
      const box = boxBetween(dr.from, dr.to);
      let pick = null;
      let finalBox = box;
      if (box.width < 8 && box.height < 8) {
        const el = elementUnder(dr.startClient.x, dr.startClient.y);
        if (el) {
          pick = describeEl(el);
          const r = el.getBoundingClientRect();
          finalBox = { x: r.left + window.scrollX, y: r.top + window.scrollY, width: r.width, height: r.height };
        }
      }
      const id = nextId();
      commit(cur().marks, [...cur().comments, { id, box: finalBox, note: "", pick }]);
      openCommentPopover(id);
      return;
    }
    if (drag) {
      const d = drag;
      drag = null;
      if (d.kind === "erase") {
        if (d.changed) commit(d.working, cur().comments);
      } else {
        commit([...cur().marks], cur().comments);
      }
      return;
    }
    if (draftMark) {
      const m = draftMark;
      draftMark = null;
      delete m._origin;
      commit([...cur().marks, m], cur().comments);
    }
  });

  window.__saturnAnnotate = {
    configure(opts) {
      ensureMounted();
      if (typeof opts.active === "boolean") {
        active = opts.active;
        if (!active) {
          hoverEl = null;
          selectedId = null;
          closePopover();
        }
      }
      if (typeof opts.tool === "string") tool = opts.tool;
      if (typeof opts.color === "string") {
        color = opts.color;
        if (selectedId != null) {
          commit(cur().marks.map((m) => (m.id === selectedId ? { ...m, color } : m)), cur().comments);
        }
      }
      if (typeof opts.sizeIdx === "number") sizeIdx = opts.sizeIdx;
      if (typeof opts.eraserIdx === "number") eraserIdx = opts.eraserIdx;
      layer.className = `layer ${active ? "active" : ""} tool-${tool}`;
      layer.style.pointerEvents = active ? "auto" : "none";
      render();
      emitCounts();
    },
    undo() {
      if (histIdx > 0) {
        histIdx--;
        selectedId = null;
        closePopover();
        render();
        emitCounts();
      }
    },
    redo() {
      if (histIdx + 1 < history.length) {
        histIdx++;
        selectedId = null;
        closePopover();
        render();
        emitCounts();
      }
    },
    clear() {
      selectedId = null;
      closePopover();
      commit([], []);
    },
    async font(family, base64) {
      try {
        const bin = atob(base64);
        const buf = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) buf[i] = bin.charCodeAt(i);
        const face = new FontFace(family, buf.buffer);
        await face.load();
        document.fonts.add(face);
        render();
      } catch {}
    },
    prepareCapture() {
      closePopover();
      hoverEl = null;
      selectedId = null;
      render(true);
      const s = cur();
      return {
        url: location.origin + location.pathname,
        title: document.title.slice(0, 160),
        markCount: s.marks.length,
        comments: s.comments.map((c, idx) => ({
          index: idx + 1,
          note: (c.note || "").trim(),
          pick: c.pick || null,
        })),
      };
    },
  };
})();
