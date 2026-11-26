// Runs in every page Saturn's browser opens, in the main frame only. It forwards Saturn's own shortcuts to the app,
// and while you pick it outlines the element under the pointer and hands the one you click to the app.
(() => {
  if (window.__saturnPick) return;
  const post = (m) => window.ipc?.postMessage(JSON.stringify(m));
  let picking = false;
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

  function set(on) {
    picking = !!on;
    document.documentElement.style.cursor = picking ? "crosshair" : "";
    if (!picking) clear();
  }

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
      const r = el.getBoundingClientRect();
      const pick = {
        url: location.href,
        title: document.title,
        selector: selector(el),
        tag: el.localName,
        text: (el.innerText || el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 300),
        html: el.outerHTML.slice(0, 2000),
        rect: [r.left, r.top, r.width, r.height],
        size: [innerWidth, innerHeight],
      };
      set(false);
      // The outline is gone from the screen before the picture is taken.
      requestAnimationFrame(() => requestAnimationFrame(() => post({ saturn: "pick", pick })));
    },
    true,
  );
  addEventListener(
    "keydown",
    (e) => {
      const mod = e.ctrlKey || e.metaKey;
      if (picking && e.key === "Escape") {
        block(e);
        set(false);
        post({ saturn: "pickEnd" });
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
  addEventListener("scroll", () => picking && under && draw(under), true);
  window.__saturnPick = set;
})();
