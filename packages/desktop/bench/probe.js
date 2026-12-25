// Loaded into Saturn's own page by run.ts, which serves the settings and collects the results.
const base = new URL(import.meta.url).searchParams.get("report");
const send = (name, data = {}) => fetch(base, { method: "POST", body: JSON.stringify({ name, at: performance.timeOrigin + performance.now(), ...data }) });
const frame = () => new Promise((r) => requestAnimationFrame(r));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (f) => {
  for (;;) {
    const v = f();
    if (v) return v;
    await frame();
  }
};

async function frames(ms, step) {
  const deltas = [];
  const start = await frame();
  let last = start;
  while (last - start < ms) {
    step(last - start);
    const t = await frame();
    deltas.push(t - last);
    last = t;
  }
  return deltas;
}

const { messages, blank } = await (await fetch(base)).json();
if (blank) {
  await frame();
  await frame();
  await send("usable");
} else {
  await until(() => document.querySelector(messages ? ".srow .session" : "#root > *"));
  const t = performance.now();
  await frame();
  await send("usable");
  if (messages) {
    // Saturn opens the latest session by itself, so the chat loads right after the sidebar.
    await until(() => [...document.querySelectorAll(".chat-user, .chat-assistant")].at(-1)?.textContent.includes(`step ${messages - 1} `));
    await frame();
    await frame();
    const nodes = document.querySelectorAll("*").length;
    await send("opened", { ms: performance.now() - t, nodes });
    await sleep(8000);
    await send("settled");
    await sleep(1000);
    const list = document.querySelector(".chat-list");
    const idle = await frames(3000, () => {});
    list.scrollTop = list.scrollHeight;
    await sleep(500);
    let before = 0;
    let travelled = 0;
    const scroll = await frames(5000, (t) => {
      const step = Math.min(list.scrollTop, (t - before) * 3);
      before = t;
      travelled += step;
      list.scrollTop -= step;
    });
    await send("scrolled", { idle, scroll, travelled, height: list.scrollHeight });
    // Reading upwards must not move the text under the reader, also when older messages are added above it.
    list.scrollTop = list.scrollHeight;
    await sleep(500);
    let drift = 0;
    const shown = () => [...document.querySelectorAll(".chat-user, .chat-assistant")];
    const first = shown()[0].textContent;
    for (let i = 0; i < 120 && list.scrollTop > 0; i++) {
      const mark = shown().find((x) => x.getBoundingClientRect().bottom > 100);
      const was = mark.getBoundingClientRect().top;
      const step = Math.min(300, list.scrollTop);
      list.scrollTop -= step;
      await frame();
      await frame();
      drift = Math.max(drift, Math.abs(mark.getBoundingClientRect().top - was - step));
    }
    const steps = shown().map((x) => Number(/step (\d+)/.exec(x.textContent)[1]));
    await send("read", { drift, count: steps.length, added: shown()[0].textContent !== first, ordered: steps.every((x, i) => !i || x === steps[i - 1] + 1) });
    const box = document.querySelector(".composer textarea, textarea");
    const typing = [];
    for (let i = 0; i < 40; i++) {
      await frame();
      const t0 = performance.now();
      box.value += "a";
      box.dispatchEvent(new InputEvent("input", { bubbles: true, data: "a" }));
      await frame();
      await new Promise((r) => {
        const c = new MessageChannel();
        c.port1.onmessage = r;
        c.port2.postMessage(0);
      });
      typing.push(performance.now() - t0);
    }
    await send("typed", { typing });
  }
}
await sleep(8000);
await send("done");
