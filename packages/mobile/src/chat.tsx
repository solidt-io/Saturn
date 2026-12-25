import { useState } from "react";
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { router } from "expo-router";
import { workSummary } from "@saturn/protocol";
import { workLabel } from "@saturn/protocol/format";
import type { ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatQuestion, WorkItem } from "@saturn/protocol";
import { StoredImages } from "./Images.tsx";
import type { FileSource } from "./Images.tsx";
import { Markdown } from "./Markdown.tsx";
import { call, useStore } from "./store.ts";
import { toneColor, toneLabel, toneOf } from "./status.ts";
import { mono, useColors } from "./theme.ts";

type Tool = Extract<ChatItem, { kind: "tool" }>;
type User = Extract<ChatItem, { kind: "user" }>;

/** Without `machine` it is a saved copy, which has no images. */
export function UserBubble({ item, machine }: { item: User; machine?: string }) {
  const c = useColors();
  const n = item.images?.length ?? 0;
  return (
    <View style={[s.user, { backgroundColor: c.userBubble }]}>
      {n > 0 && machine && <StoredImages machine={machine} ids={item.images!} />}
      {n > 0 && !machine && <Text style={{ color: c.text, opacity: 0.8, fontSize: 13 }}>{n === 1 ? "1 image" : `${n} images`}</Text>}
      {!!item.text && (
        <Text selectable style={{ color: c.text, fontSize: 16, lineHeight: 23 }}>
          {item.text}
        </Text>
      )}
    </View>
  );
}

export function Assistant({ text, from }: { text: string; from?: FileSource }) {
  return (
    <View style={s.assistant}>
      <Markdown text={text} from={from} />
    </View>
  );
}

function Fold(p: { head: React.ReactNode; open: boolean; onToggle: () => void; children: React.ReactNode; label: string }) {
  return (
    <View style={s.fold}>
      <Pressable onPress={p.onToggle} accessibilityRole="button" accessibilityState={{ expanded: p.open }} accessibilityLabel={p.label} hitSlop={6}>
        {p.head}
      </Pressable>
      {p.open && p.children}
    </View>
  );
}

const PRE_LINES = 80;

/** Long output is cut to its first lines; the whole of it is on the desktop. */
function Pre({ text }: { text: string }) {
  const c = useColors();
  const lines = text.split("\n");
  const shown = lines.length > PRE_LINES ? lines.slice(0, PRE_LINES).join("\n") + `\n… ${lines.length - PRE_LINES} more lines` : text;
  return (
    <ScrollView horizontal style={[s.pre, { backgroundColor: c.code, borderColor: c.sep }]} contentContainerStyle={{ padding: 8 }}>
      <Text selectable style={{ fontFamily: mono, fontSize: 12, lineHeight: 17, color: c.sec }}>
        {shown.length > 12000 ? shown.slice(0, 12000) + "\n…" : shown}
      </Text>
    </ScrollView>
  );
}

export function ToolRow({ item, expanded, machine }: { item: Tool; expanded: boolean; machine: string }) {
  const c = useColors();
  const [open, setOpen] = useState(expanded);
  const icon = item.status === "running" ? "…" : item.status === "error" ? "✗" : "✓";
  const color = item.status === "error" ? c.red : item.status === "running" ? c.acc : c.ter;
  const row = (
    <Fold
      open={open}
      onToggle={() => setOpen(!open)}
      label={`${item.name} ${item.summary}`}
      head={
        <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
          <Text style={{ color, width: 14, textAlign: "center" }}>{icon}</Text>
          <Text style={{ color: c.sec, fontSize: 14, fontWeight: "600" }}>{item.name}</Text>
          <Text numberOfLines={1} style={{ color: c.ter, fontSize: 13, fontFamily: mono, flex: 1 }}>
            {item.summary}
          </Text>
        </View>
      }
    >
      {!!item.detail && item.detail !== item.summary && <Pre text={item.detail} />}
      {!!item.output && <Pre text={item.output} />}
    </Fold>
  );
  if (!item.images?.length) return row;
  return (
    <View style={{ gap: 6 }}>
      {row}
      <View style={{ paddingHorizontal: 38 }}>
        <StoredImages machine={machine} ids={item.images} />
      </View>
    </View>
  );
}

export function Reasoning({ text, live, expanded }: { text: string; live: boolean; expanded: boolean }) {
  const c = useColors();
  const [open, setOpen] = useState(expanded);
  return (
    <Fold
      open={open}
      onToggle={() => setOpen(!open)}
      label={live ? "Thinking" : "Thought"}
      head={
        <Text style={{ color: c.ter, fontSize: 14 }}>
          {live ? "Thinking…" : "Thought"} {open ? "▾" : "▸"}
        </Text>
      }
    >
      <Text selectable style={{ color: c.sec, fontSize: 14, lineHeight: 20 }}>
        {text}
      </Text>
    </Fold>
  );
}

/** The work between two messages, folded to one line; while the agent is on it the line shows the latest step. */
export function Work({ items, live, expanded, machine }: { items: WorkItem[]; live: string | null; expanded: boolean; machine: string }) {
  const c = useColors();
  const [open, setOpen] = useState(expanded);
  const sum = workSummary(items);
  const label = workLabel(sum);
  const working = items.some((it) => it.id === live);
  const images = items.flatMap((it) => (it.kind === "tool" ? (it.images ?? []) : []));
  const step = items.findLast((it): it is Tool => it.kind === "tool");
  const title = working ? "Working…" : label.title;
  return (
    <View style={{ gap: 8 }}>
      <Fold
        open={open}
        onToggle={() => setOpen(!open)}
        label={[title, label.steps, sum.failed ? `${sum.failed} failed` : ""].filter(Boolean).join(", ")}
        head={
          <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
            {working && <ActivityIndicator size="small" />}
            <Text style={{ color: c.sec, fontSize: 14 }}>{title}</Text>
            {working && !open && (
              <Text numberOfLines={1} style={{ color: c.ter, fontSize: 13, fontFamily: mono, flexShrink: 1 }}>
                {step?.summary || step?.name}
              </Text>
            )}
            <Text style={{ color: c.ter, fontSize: 13 }}>{label.steps}</Text>
            {sum.failed > 0 && <Text style={{ color: c.red, fontSize: 13 }}>{sum.failed} failed</Text>}
            <Text style={{ color: c.ter, fontSize: 14 }}>{open ? "▾" : "▸"}</Text>
          </View>
        }
      >
        {null}
      </Fold>
      {open &&
        items.map((it) =>
          it.kind === "tool" ? <ToolRow key={it.id} item={it} machine={machine} expanded={expanded} /> : <Reasoning key={it.id} text={it.text} live={it.id === live} expanded={false} />,
        )}
      {!open && images.length > 0 && (
        <View style={{ paddingHorizontal: 38 }}>
          <StoredImages machine={machine} ids={images} />
        </View>
      )}
    </View>
  );
}

export function Notice({ text, tone }: { text: string; tone: "info" | "error" }) {
  const c = useColors();
  return <Text style={{ color: tone === "error" ? c.red : c.sec, fontSize: 14, paddingHorizontal: 16 }}>{text}</Text>;
}

export function Approval(p: { machine: string; id: string; a: ChatApproval }) {
  return p.a.questions?.length ? <Questions {...p} /> : <Permission {...p} />;
}

function Questions({ machine, id, a }: { machine: string; id: string; a: ChatApproval }) {
  const c = useColors();
  const qs: ChatQuestion[] = a.questions ?? [];
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [shown, setShown] = useState<Record<string, boolean>>({});
  const [sent, setSent] = useState(false);
  const text = (q: ChatQuestion): string => (q.secret ? (typed[q.id] ?? "") : (typed[q.id] ?? "").trim());
  // Typing an answer of your own replaces the pick of a single-choice question.
  const answer = (q: ChatQuestion): string[] => {
    const t = text(q) ? [text(q)] : [];
    return q.multi ? [...(picked[q.id] ?? []), ...t] : t.length ? t : (picked[q.id] ?? []);
  };
  const done = qs.every((q) => answer(q).length > 0);
  const send = (answers: ChatAnswers, secret: string[]) => {
    setSent(true);
    call(machine, "chat.answer", { id, approval: a.id, answers, secret }).catch(() => setSent(false));
  };
  const submit = () => {
    if (!done || sent) return;
    send(
      Object.fromEntries(qs.map((q) => [q.id, answer(q)])),
      qs.filter((q) => q.secret && text(q)).map((q) => q.id),
    );
  };
  const pick = (q: ChatQuestion, label: string) => {
    if (sent) return;
    if (!q.multi) {
      setTyped({ ...typed, [q.id]: "" });
      setPicked({ ...picked, [q.id]: [label] });
      if (qs.length === 1) send({ [q.id]: [label] }, []);
      return;
    }
    const cur = picked[q.id] ?? [];
    setPicked({ ...picked, [q.id]: cur.includes(label) ? cur.filter((l) => l !== label) : [...cur, label] });
  };
  const skip = () => {
    setSent(true);
    call(machine, "chat.approve", { id, approval: a.id, decision: "deny" }).catch(() => setSent(false));
  };
  return (
    <View style={[s.approval, { backgroundColor: c.card, borderColor: c.acc, gap: 16 }]} accessibilityRole="alert">
      {qs.map((q) => (
        <View key={q.id} style={{ gap: 8 }}>
          {!!q.header && <Text style={{ color: c.acc, fontSize: 12, fontWeight: "700", textTransform: "uppercase", letterSpacing: 0.5 }}>{q.header}</Text>}
          <Text style={{ color: c.text, fontSize: 16, fontWeight: "600" }}>{q.question}</Text>
          {q.options.map((o) => {
            const on = (picked[q.id] ?? []).includes(o.label) && (q.multi || !text(q));
            return (
              <Pressable
                key={o.label}
                disabled={sent}
                onPress={() => pick(q, o.label)}
                accessibilityRole={q.multi ? "checkbox" : "radio"}
                accessibilityState={{ checked: on, disabled: sent }}
                style={({ pressed }) => [s.option, { borderColor: on ? c.acc : c.sep, backgroundColor: on ? c.fill : pressed ? c.card2 : "transparent", opacity: sent ? 0.6 : 1 }]}
              >
                <Text style={{ color: c.text, fontSize: 15, fontWeight: "500" }}>{o.label}</Text>
                {!!o.description && <Text style={{ color: c.sec, fontSize: 13 }}>{o.description}</Text>}
              </Pressable>
            );
          })}
          {(q.other || !q.options.length) && (
            <View style={[s.other, { borderColor: c.sep, backgroundColor: c.bg }]}>
              {q.secret && <Text style={{ color: c.sec, fontSize: 13 }}>🔒</Text>}
              <TextInput
                value={typed[q.id] ?? ""}
                onChangeText={(v) => setTyped({ ...typed, [q.id]: v })}
                editable={!sent}
                secureTextEntry={q.secret && !shown[q.id]}
                autoCapitalize="none"
                autoCorrect={!q.secret}
                autoComplete={q.secret ? "off" : undefined}
                textContentType={q.secret ? "password" : undefined}
                placeholder={q.secret ? "Secret" : q.options.length ? "Something else…" : "Your answer"}
                placeholderTextColor={c.ter}
                onSubmitEditing={submit}
                returnKeyType="send"
                style={{ flex: 1, color: c.text, fontSize: 15, fontFamily: q.secret ? mono : undefined, paddingVertical: 8 }}
                accessibilityLabel={q.secret ? `${q.header || q.question} (secret)` : `Answer to ${q.header || q.question}`}
              />
              {q.secret && (
                <Pressable onPress={() => setShown({ ...shown, [q.id]: !shown[q.id] })} hitSlop={8} accessibilityRole="button" accessibilityLabel={shown[q.id] ? "Hide" : "Show"}>
                  <Text style={{ color: c.acc, fontSize: 14 }}>{shown[q.id] ? "Hide" : "Show"}</Text>
                </Pressable>
              )}
            </View>
          )}
        </View>
      ))}
      <View style={{ flexDirection: "row", gap: 8 }}>
        <Pressable
          disabled={!done || sent}
          onPress={submit}
          accessibilityRole="button"
          style={({ pressed }) => [s.approve, { backgroundColor: c.acc, opacity: !done || sent ? 0.5 : pressed ? 0.75 : 1 }]}
        >
          <Text style={{ color: c.onAcc, fontSize: 15, fontWeight: "600" }}>Answer</Text>
        </Pressable>
        <Pressable disabled={sent} onPress={skip} accessibilityRole="button" style={({ pressed }) => [s.approve, { backgroundColor: c.fill, opacity: sent ? 0.5 : pressed ? 0.75 : 1 }]}>
          <Text style={{ color: c.text, fontSize: 15, fontWeight: "600" }}>Skip</Text>
        </Pressable>
      </View>
    </View>
  );
}

function Permission({ machine, id, a }: { machine: string; id: string; a: ChatApproval }) {
  const c = useColors();
  const [open, setOpen] = useState(false);
  const [sent, setSent] = useState(false);
  const decide = (decision: ApprovalDecision) => {
    setSent(true);
    call(machine, "chat.approve", { id, approval: a.id, decision }).catch(() => setSent(false));
  };
  return (
    <View style={[s.approval, { backgroundColor: c.card, borderColor: c.orange }]} accessibilityRole="alert">
      <Text style={{ color: c.text, fontSize: 16, fontWeight: "600" }}>{a.title}</Text>
      {!!a.detail && (
        <Pressable onPress={() => setOpen(!open)} hitSlop={6}>
          <Text style={{ color: c.acc, fontSize: 14 }}>{open ? "Hide details" : "Show details"}</Text>
        </Pressable>
      )}
      {open && <Pre text={a.detail} />}
      <View style={{ flexDirection: "row", gap: 8 }}>
        {(
          [
            ["allow", "Allow"],
            ["always", "Always"],
            ["deny", "Deny"],
          ] as const
        ).map(([d, label]) => (
          <Pressable
            key={d}
            disabled={sent}
            onPress={() => decide(d)}
            accessibilityRole="button"
            style={({ pressed }) => [s.approve, { backgroundColor: d === "allow" ? c.acc : c.fill, opacity: sent ? 0.5 : pressed ? 0.75 : 1 }]}
          >
            <Text style={{ color: d === "allow" ? c.onAcc : d === "deny" ? c.red : c.text, fontSize: 15, fontWeight: "600" }}>{label}</Text>
          </Pressable>
        ))}
      </View>
    </View>
  );
}

/** A task the agent delegated: it works in a session of its own, which this opens. */
export function TaskRow({ machine, id }: { machine: string; id: string }) {
  const c = useColors();
  const session = useStore((st) => st.machines[machine]?.sessions[id]);
  const live = useStore((st) => st.machines[machine]?.live[id]);
  if (!session) return <Text style={{ color: c.ter, fontSize: 13, paddingHorizontal: 16 }}>Task {id} was archived</Text>;
  const t = toneOf(session, live);
  return (
    <Pressable
      onPress={() => router.push({ pathname: "/session/[machine]/[id]", params: { machine, id } })}
      style={({ pressed }) => [s.task, { backgroundColor: pressed ? c.fill : c.card, borderColor: c.sep }]}
      accessibilityRole="button"
      accessibilityLabel={`Task: ${session.title}, ${toneLabel[t]}`}
    >
      <View style={{ width: 8, height: 8, borderRadius: 4, backgroundColor: toneColor(t, c) }} />
      <View style={{ flex: 1 }}>
        <Text numberOfLines={1} style={{ color: c.text, fontSize: 15, fontWeight: "500" }}>
          {session.title}
        </Text>
        <Text numberOfLines={1} style={{ color: c.sec, fontSize: 13 }}>
          {[session.agent, toneLabel[t]].filter(Boolean).join(" · ")}
        </Text>
      </View>
      <Text style={{ color: c.ter, fontSize: 18 }}>›</Text>
    </Pressable>
  );
}

const s = StyleSheet.create({
  user: { alignSelf: "flex-end", maxWidth: "88%", borderRadius: 18, borderBottomRightRadius: 5, paddingHorizontal: 14, paddingVertical: 9, marginHorizontal: 12, gap: 4 },
  assistant: { paddingHorizontal: 16 },
  fold: { paddingHorizontal: 16, gap: 6 },
  pre: { borderRadius: 8, borderWidth: StyleSheet.hairlineWidth, flexGrow: 0 },
  approval: { marginHorizontal: 12, borderRadius: 14, borderWidth: 1, padding: 14, gap: 10 },
  approve: { flex: 1, borderRadius: 10, paddingVertical: 10, alignItems: "center" },
  option: { borderRadius: 10, borderWidth: 1, paddingHorizontal: 12, paddingVertical: 9, gap: 2 },
  other: { flexDirection: "row", alignItems: "center", gap: 8, borderRadius: 10, borderWidth: 1, paddingHorizontal: 10 },
  task: { marginHorizontal: 12, borderRadius: 12, borderWidth: StyleSheet.hairlineWidth, padding: 12, flexDirection: "row", alignItems: "center", gap: 10 },
});
