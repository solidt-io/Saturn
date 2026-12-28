/** Use native ranges so searching doesn't replace selectable Markdown or code nodes. */
export function messageMatches(row: HTMLElement, query: string) {
  const ranges: Range[] = [];
  if (!query) return ranges;
  const literal = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.parentElement?.closest("button,.code-head,.katex-mathml")) continue;
    const value = node.textContent ?? "";
    for (const match of value.matchAll(literal)) {
      const range = document.createRange();
      range.setStart(node, match.index);
      range.setEnd(node, match.index + match[0].length);
      ranges.push(range);
    }
  }
  return ranges;
}
