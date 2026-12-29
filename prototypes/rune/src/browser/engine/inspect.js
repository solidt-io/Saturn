// Executed only in a dedicated isolated world by a desktop gesture. This
// world contains no bridge to Saturn. Input comes in as JSON values.
({action, point, id, search, reverse}) => {
    const active = document.activeElement;
    if (action === "copy") {
        if (active instanceof HTMLInputElement && active.type === "password") return "";
        if ((active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) &&
            active.selectionStart !== null) {
            return active.value.slice(active.selectionStart, active.selectionEnd).slice(0, 262144);
        }
        return String(getSelection()).slice(0, 262144);
    }
    if (action === "find") {
        if (!search) { getSelection()?.removeAllRanges(); return true; }
        return window.find(search, false, reverse, true);
    }
    const selector = element => {
        const path = [];
        for (let e = element; e && e.nodeType === 1 && path.length < 6; e = e.parentElement) {
            let item = e.localName;
            if (e.id) { path.unshift(item + "#" + CSS.escape(e.id.slice(0, 100))); break; }
            for (const cls of Array.from(e.classList).slice(0, 2)) item += "." + CSS.escape(cls.slice(0, 40));
            let n = 1;
            for (let s = e.previousElementSibling; s && n < 1000; s = s.previousElementSibling) {
                if (s.localName === e.localName) n++;
            }
            if (n > 1 || e.nextElementSibling) item += ":nth-of-type(" + n + ")";
            path.unshift(item);
        }
        return path.join(" > ").slice(0, 360);
    };
    const describe = e => {
        if (!e?.isConnected) throw new Error("The selected element changed");
        const r = e.getBoundingClientRect();
        const props = ["display", "position", "width", "height", "padding", "margin",
            "gap", "justify-content", "align-items", "background-color", "color", "font-family",
            "font-size", "font-weight", "line-height", "border", "border-radius", "box-shadow"];
        const style = getComputedStyle(e);
        const css = props.map(p => p + ": " + style.getPropertyValue(p).slice(0, 160) + ";").join(" ");
        // Never clone a potentially huge subtree or transport arbitrary
        // attributes and hidden field values out of the web process.
        const escaped = value => value.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");
        const tag = escaped(e.localName.slice(0, 100));
        let html = "<" + tag;
        for (const name of ["id", "class", "role", "aria-label", "type", "placeholder", "alt", "title"]) {
            if (e.hasAttribute(name)) html += " " + name + '="' + escaped(e.getAttribute(name).slice(0, 120)) + '"';
        }
        html += ">";
        if (!["input", "select", "textarea"].includes(e.localName) && !e.isContentEditable) {
            let n = 0;
            for (let child = e.firstChild; child && n++ < 10; child = child.nextSibling) {
                if (child.nodeType === 3) html += escaped(child.data.slice(0, 160));
                else if (child.nodeType === 1) html += "…";
            }
        }
        return {
            selector: selector(e), html: (html + "</" + tag + ">").slice(0, 1200), css: css.slice(0, 1200),
            rect: [r.x / innerWidth, r.y / innerHeight, r.width / innerWidth, r.height / innerHeight]
        };
    };
    if (action === "inspect") return describe(document.elementFromPoint(...point));
    let state = globalThis.__saturnSelection;
    if (!state || state.id !== id) {
        if (action === "review") throw new Error("The selection changed");
        state = globalThis.__saturnSelection = {id, items: []};
    }
    if (action === "pick") {
        const e = document.elementFromPoint(...point);
        if (!e) throw new Error("Choose a visible element");
        const index = state.items.indexOf(e);
        if (index >= 0) state.items.splice(index, 1);
        else if (state.items.length < 12) state.items.push(e);
        else throw new Error("Select up to twelve elements");
    }
    return state.items.map(describe);
}
