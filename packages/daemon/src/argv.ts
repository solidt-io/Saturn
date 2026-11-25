export function splitWords(s: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: '"' | "'" | null = null;
  let has = false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < s.length) cur += s[++i];
      else cur += c;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      has = true;
    } else if (c === "\\" && i + 1 < s.length) {
      cur += s[++i];
      has = true;
    } else if (/\s/.test(c)) {
      if (has || cur) out.push(cur);
      cur = "";
      has = false;
    } else {
      cur += c;
    }
  }
  if (quote) throw new Error(`unclosed ${quote} in: ${s}`);
  if (has || cur) out.push(cur);
  return out;
}

export function fillTemplate(template: string, vars: Record<string, string | null | undefined>): string[] {
  const words = splitWords(template);
  const out: string[] = [];
  for (const w of words) {
    const whole = /^\{(\w+)\}$/.exec(w);
    if (whole) {
      const v = vars[whole[1]];
      if (v === undefined || v === null || v === "") {
        const prev = out[out.length - 1];
        if (prev && prev.startsWith("-")) out.pop();
        continue;
      }
      out.push(v);
      continue;
    }
    // An empty VAR= would override the agent's own default with "", so drop the assignment instead.
    const assign = /^\w+=\{(\w+)\}$/.exec(w);
    if (assign && !vars[assign[1]]) continue;
    out.push(w.replace(/\{(\w+)\}/g, (_, k: string) => vars[k] ?? ""));
  }
  return out;
}

export function quote(arg: string): string {
  if (arg === "") return "''";
  if (/^[\w@%+=:,./-]+$/.test(arg)) return arg;
  return "'" + arg.replace(/'/g, "'\\''") + "'";
}

export function display(argv: string[]): string {
  return argv.map(quote).join(" ");
}
