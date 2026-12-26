import { Marked } from "marked";
import DOMPurify from "dompurify";

// Never load remote images as a side effect of reading a teammate's page.
const markdown = new Marked({
  gfm: true,
  renderer: {
    html: ({ text }) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;"),
    image: ({ text }) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;"),
  },
});

export function renderPage(source: string) {
  const fragment = DOMPurify.sanitize(markdown.parse(source, { async: false }), {
    RETURN_DOM_FRAGMENT: true,
    ALLOWED_TAGS: [
      "p",
      "br",
      "hr",
      "h1",
      "h2",
      "h3",
      "h4",
      "h5",
      "h6",
      "ul",
      "ol",
      "li",
      "input",
      "a",
      "strong",
      "em",
      "del",
      "pre",
      "code",
      "blockquote",
      "table",
      "thead",
      "tbody",
      "tr",
      "th",
      "td",
    ],
    ALLOWED_ATTR: ["href", "title", "start", "align", "type", "checked", "disabled"],
    ALLOW_DATA_ATTR: false,
  });
  const doc = document.createElement("div");
  if (fragment) doc.append(fragment);
  for (const a of doc.querySelectorAll("a")) {
    const href = a.getAttribute("href") ?? "";
    if (/^#page-\d+$/.test(href)) continue;
    if (!/^https?:\/\//i.test(href)) a.removeAttribute("href");
    else {
      a.rel = "noopener noreferrer";
      a.target = "_blank";
    }
  }
  for (const input of doc.querySelectorAll("input")) {
    input.type = "checkbox";
    input.disabled = true;
  }
  const headings = [...doc.querySelectorAll("h1,h2,h3,h4")].map((h, i) => {
    h.id = "doc-section-" + i;
    return { id: h.id, title: h.textContent, level: Number(h.tagName[1]) };
  });
  return { html: doc.innerHTML, headings };
}
