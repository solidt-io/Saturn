import { expect, test } from "bun:test";
import type { ChatItem } from "@saturn/protocol";
import { nextPart, plain } from "../src/spoken.ts";
import { Voice, type Ears, type Talk } from "../src/voice.ts";

test("markdown is read as words", () => {
  expect(plain("## Status\n- **Saturn**: see [the PR](https://x.dev/1) and `bun_test`\n")).toBe("Status\nSaturn: see the PR and bun_test");
  expect(plain("| A | B |\n|---|---|\n| 1 | 2 |")).toBe("A, B\n1, 2");
  expect(plain("Se https://www.example.com/a/b?c=1 nu")).toBe("Se example.com nu");
  expect(plain("snake_case_name og 2 * 3 * 4, *vigtigt*")).toBe("snake_case_name og 2 * 3 * 4, vigtigt");
});

test("a reply is said by whole sentences as it is written, without code", () => {
  expect(nextPart("Hej. Jeg kig", 0, false)).toEqual({ say: "Hej.", next: 5 });
  expect(nextPart("Hej. Jeg kig", 5, false)).toEqual({ say: "", next: 5 });
  expect(nextPart("Hej. Jeg kig", 5, true)).toEqual({ say: "Jeg kig", next: 12 });
  expect(nextPart("完了。次は", 0, false)).toEqual({ say: "完了。", next: 3 });
  const code = "Kør:\n```sh\nrm -rf x. y\n```\nFærdig.";
  const first = nextPart(code, 0, true);
  expect(first.say).toBe("Kør:");
  expect(nextPart(code.slice(0, 18), first.next, false)).toEqual({ say: "", next: first.next });
  expect(nextPart(code, first.next, true)).toEqual({ say: "Færdig.", next: code.length });
  let at = 0;
  const long = "ord ".repeat(2000).trim();
  let words = 0;
  while (at < long.length) {
    const part = nextPart(long, at, true);
    expect(part.say.length).toBeLessThanOrEqual(3000);
    words += part.say.split(" ").length;
    at = part.next;
  }
  expect(words).toBe(2000);
});

const user = (text: string): ChatItem => ({ kind: "user", id: "u" + text, text });
const bot = (text: string): ChatItem => ({ kind: "assistant", id: "a", text });
const talk = (busy: boolean, ...items: ChatItem[]): Talk => ({ busy, items, approvals: [] });

function setup(send: () => Promise<void> = async () => {}) {
  const said: string[] = [];
  const sent: string[] = [];
  const calls = { interrupts: 0 };
  let on: Parameters<Ears["listen"]>[1] | undefined;
  let done: (() => void) | undefined;
  const voice = new Voice(
    { listen: (_, handlers) => (on = handlers), stop: () => (on = undefined) },
    {
      say: (text, _, end) => {
        said.push(text);
        done = end;
      },
      stop: () => (done = undefined),
    },
    {
      send: (text) => {
        sent.push(text);
        return send();
      },
      interrupt: async () => void calls.interrupts++,
    },
    "da-DK",
    () => {},
  );
  return {
    voice,
    said,
    sent,
    calls,
    hear: async (text: string) => {
      on!.final(text);
      await Bun.sleep(0);
    },
    silence: () => on!.silence(),
    spoken: () => done!(),
    listening: () => !!on && voice.state.phase === "listening",
  };
}

test("a spoken turn goes from listening to the reply and back", async () => {
  const t = setup();
  t.voice.update(talk(false, user("før"), bot("Gammelt svar.")));
  t.voice.start();
  expect(t.listening()).toBe(true);
  await t.hear(" Hvad mangler? ");
  expect(t.sent).toEqual(["Hvad mangler?"]);
  expect(t.voice.state.phase).toBe("thinking");
  const before = [user("før"), bot("Gammelt svar."), user("nu")];
  t.voice.update(talk(true, ...before));
  t.voice.update(talk(true, ...before, bot("To venter. Den fø")));
  expect(t.said).toEqual(["To venter."]);
  t.voice.update(talk(false, ...before, bot("To venter. Den første er Saturn.")));
  t.spoken();
  expect(t.said).toEqual(["To venter.", "Den første er Saturn."]);
  expect(t.voice.state.phase).toBe("speaking");
  t.spoken();
  expect(t.listening()).toBe(true);
});

test("a new thread that is not loaded yet is waited for", async () => {
  const t = setup();
  t.voice.start();
  await t.hear("hej");
  expect(t.voice.state.phase).toBe("thinking");
  t.voice.update(talk(false, user("hej")));
  expect(t.voice.state.phase).toBe("thinking");
  t.voice.update(talk(false, user("hej"), bot("Hej.")));
  expect(t.said).toEqual(["Hej."]);
});

test("cutting in stops the bot and drops the rest of its reply", async () => {
  const t = setup();
  t.voice.start();
  await t.hear("hej");
  t.voice.update(talk(true, user("hej"), bot("Et. ")));
  t.voice.tap();
  expect(t.calls.interrupts).toBe(1);
  t.voice.update(talk(true, user("hej"), bot("Et. To. ")));
  t.voice.update(talk(false, user("hej"), bot("Et. To. Tre.")));
  expect(t.said).toEqual(["Et."]);
  expect(t.listening()).toBe(true);
});

test("pausing mid-reply says the unfinished part again on resume", async () => {
  const t = setup();
  t.voice.start();
  await t.hear("hej");
  t.voice.update(talk(false, user("hej"), bot("Hej igen.")));
  t.voice.pause();
  t.voice.start();
  expect(t.said).toEqual(["Hej igen.", "Hej igen."]);
});

test("a failed send is said, keeps the words and can be sent again", async () => {
  let fails = true;
  const t = setup(async () => {
    if (fails) throw new Error("hub is offline");
  });
  t.voice.start();
  await t.hear("hej");
  expect(t.voice.state).toMatchObject({ phase: "paused", heard: "hej", error: "hub is offline" });
  expect(t.said).toEqual(["hub is offline"]);
  fails = false;
  t.voice.retry();
  await Bun.sleep(0);
  expect(t.sent).toEqual(["hej", "hej"]);
  expect(t.voice.state.phase).toBe("thinking");
});

test("an approval in the bot's own thread is read once, and long silence pauses", async () => {
  const t = setup();
  t.voice.start();
  await t.hear("hej");
  const waiting = { ...talk(true, user("hej")), approvals: [{ id: "1", title: "Run ls", detail: "" }] };
  t.voice.update(waiting);
  t.spoken();
  t.voice.update({ ...waiting });
  expect(t.said).toEqual(["Run ls"]);
  t.voice.update(talk(false, user("hej")));
  expect(t.listening()).toBe(true);
  for (let i = 0; i < 15; i++) t.silence();
  expect(t.voice.state.phase).toBe("paused");
});
