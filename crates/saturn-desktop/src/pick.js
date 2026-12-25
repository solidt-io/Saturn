// Runs in every page Saturn's browser opens, in the main frame only. It forwards Saturn's own shortcuts to the app,
// and while you pick it outlines the element under the pointer and hands the one you click to the app.
(() => {
  if (window.__saturnPick) return;
  const post = (m) => window.ipc?.postMessage(JSON.stringify(m));
  let picking = false;
  let request = 0;
  let multiple = false;
  let oldCursor;
  const marks = [];

  // Rebuild a bounded structural excerpt. Never serialize live form state,
  // URLs, data attributes, scripts or contenteditable text.
  function excerpt(el) {
    let budget = 100;
    function copy(node, depth) {
      if (--budget < 0 || depth > 8) return "";
      if (node.nodeType === 3) return node.nodeValue.slice(0, 300).replace(/&/g, "&amp;").replace(/</g, "&lt;");
      if (node.nodeType !== 1 || node.matches("script,style,template,noscript,svg,iframe,object")) return "";
      const tag = node.localName;
      let html = "<" + tag;
      for (const key of ["id", "class", "role", "type", "disabled"]) {
        const value = node.getAttribute(key);
        if (value !== null) html += " " + key + '="' + value.slice(0, 120).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;") + '"';
      }
      html += ">";
      if (node.closest("input,textarea,select,option,[contenteditable],[role=textbox]")) html += "[redacted]";
      else
        for (const child of node.childNodes) {
          if (budget <= 0 || html.length >= 1200) break;
          html += copy(child, depth + 1);
        }
      return html + "</" + tag + ">";
    }
    return copy(el, 0).slice(0, 1200);
  }

  function describe(el) {
    const r = el.getBoundingClientRect();
    const computed = getComputedStyle(el);
    const css = {};
    for (const name of [
      "display",
      "position",
      "width",
      "height",
      "gap",
      "padding",
      "margin",
      "border",
      "border-radius",
      "background-color",
      "color",
      "font-size",
      "font-weight",
      "line-height",
      "text-align",
      "align-items",
      "justify-content",
      "opacity",
    ]) {
      const value = computed.getPropertyValue(name);
      if (value && value.length < 150) css[name] = value;
    }
    return {
      url: location.origin + location.pathname,
      title: document.title.slice(0, 160),
      selector: selector(el).slice(0, 360),
      tag: el.localName,
      html: excerpt(el),
      css,
      rect: [r.left, r.top, r.width, r.height],
      size: [innerWidth, innerHeight],
    };
  }
  let box = null;
  let label = null;
  let under = null;

  const esc = (s) => (window.CSS?.escape ? CSS.escape(s) : s.replace(/[^\w-]/g, "\\$&"));

  function part(el) {
    let s = el.localName;
    const classes = [...el.classList].filter((c) => /^[A-Za-z_][\w-]*$/.test(c) && c.length < 32).slice(0, 2);
    if (classes.length) s += classes.map((c) => "." + esc(c)).join("");
    const parent = el.parentElement;
    if (parent) {
      const same = [...parent.children].filter((c) => c.localName === el.localName);
      if (same.length > 1) s += `:nth-of-type(${same.indexOf(el) + 1})`;
    }
    return s;
  }

  function selector(el) {
    const parts = [];
    for (let e = el; e && e.nodeType === 1 && parts.length < 6; e = e.parentElement) {
      if (e.id && document.querySelectorAll("#" + esc(e.id)).length === 1) {
        parts.unshift("#" + esc(e.id));
        break;
      }
      parts.unshift(part(e));
      if (e.localName === "body" || e.localName === "html") break;
      const s = parts.join(" > ");
      try {
        if (document.querySelectorAll(s).length === 1) break;
      } catch {}
    }
    return parts.join(" > ");
  }

  function draw(el) {
    if (!box) {
      box = document.createElement("div");
      box.style.cssText =
        "position:fixed;z-index:2147483647;pointer-events:none;border:2px solid #0a84ff;background:rgba(10,132,255,.12);border-radius:3px;box-sizing:border-box;transition:all 60ms";
      label = document.createElement("div");
      label.style.cssText =
        "position:fixed;z-index:2147483647;pointer-events:none;font:600 11px/1.6 system-ui,sans-serif;color:#fff;background:#0a84ff;padding:0 6px;border-radius:3px;white-space:nowrap;max-width:60vw;overflow:hidden;text-overflow:ellipsis";
      document.documentElement.append(box, label);
    }
    const r = el.getBoundingClientRect();
    Object.assign(box.style, { left: r.left + "px", top: r.top + "px", width: r.width + "px", height: r.height + "px", display: "block" });
    label.textContent = `${part(el)}  ${Math.round(r.width)}×${Math.round(r.height)}`;
    const top = r.top > 20 ? r.top - 19 : r.bottom + 3;
    Object.assign(label.style, { left: Math.max(0, r.left) + "px", top: top + "px", display: "block" });
  }

  function clear() {
    box?.remove();
    label?.remove();
    box = label = under = null;
  }

  function set(on, id, batch) {
    if (picking) document.documentElement.style.cursor = oldCursor;
    clear();
    for (const entry of marks.splice(0)) entry.badge.remove();
    picking = !!on;
    multiple = !!batch;
    request = id;
    if (picking) {
      oldCursor = document.documentElement.style.cursor;
      document.documentElement.style.cursor = "crosshair";
    }
  }

  function finish(elements) {
    const id = request;
    set(false);
    const picks = elements.map(describe);
    requestAnimationFrame(() => requestAnimationFrame(() => post({ saturn: "pick", id, picks })));
  }

  function updateMarks() {
    for (const { el, badge } of marks) {
      const r = el.getBoundingClientRect();
      badge.style.left = Math.max(0, r.left) + "px";
      badge.style.top = Math.max(0, r.top) + "px";
    }
  }

  window.__saturnReview = (id) => {
    if (id !== request || !multiple || !picking) return;
    const visible = marks
      .map((m) => m.el)
      .filter((el) => {
        const r = el.getBoundingClientRect();
        return el.isConnected && r.width && r.height && r.right > 0 && r.bottom > 0 && r.left < innerWidth && r.top < innerHeight;
      });
    if (visible.length !== marks.length) {
      post({ saturn: "pickEnd", id, moved: true });
      set(false);
      return;
    }
    finish(visible);
  };

  const block = (e) => {
    if (!picking) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  };

  addEventListener(
    "pointermove",
    (e) => {
      if (!picking) return;
      const el = document.elementFromPoint(e.clientX, e.clientY);
      if (el && el !== under && el !== box && el !== label) {
        under = el;
        draw(el);
      }
    },
    true,
  );
  for (const t of ["pointerdown", "pointerup", "mousedown", "mouseup", "dblclick", "contextmenu", "auxclick"]) addEventListener(t, block, true);
  addEventListener(
    "click",
    (e) => {
      if (!picking) return;
      block(e);
      const el = document.elementFromPoint(e.clientX, e.clientY);
      if (!el) return;
      if (!multiple) return finish([el]);
      const index = marks.findIndex((m) => m.el === el);
      if (index >= 0) marks.splice(index, 1)[0].badge.remove();
      else if (marks.length < 12) {
        const badge = document.createElement("span");
        badge.style.cssText =
          "position:fixed;pointer-events:none;z-index:2147483647;font:bold 14px/24px sans-serif;width:24px;text-align:center;border-radius:50%;background:#c02648;color:white";
        document.documentElement.append(badge);
        marks.push({ el, badge });
      }
      marks.forEach((m, i) => {
        m.badge.textContent = String(i + 1);
      });
      updateMarks();
    },
    true,
  );
  addEventListener(
    "keydown",
    (e) => {
      const mod = e.ctrlKey || e.metaKey;
      if (picking && e.key === "Escape") {
        block(e);
        post({ saturn: "pickEnd", id: request });
        set(false);
      } else if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        post({ saturn: "key", key: "url" });
      } else if (mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === "o") {
        e.preventDefault();
        post({ saturn: "key", key: "toggle" });
      }
    },
    true,
  );
  addEventListener(
    "scroll",
    () => {
      if (!picking) return;
      updateMarks();
      if (under) draw(under);
    },
    true,
  );
  addEventListener("resize", updateMarks);
  window.__saturnPick = set;
})();
