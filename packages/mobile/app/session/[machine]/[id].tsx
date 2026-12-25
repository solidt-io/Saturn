import { designPrompt } from "@saturn/protocol/preview";
import { Dictation } from "../../../src/Dictation.tsx";
import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, ActivityIndicator, FlatList, Pressable, StyleSheet, Text, TextInput, View } from "react-native";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { useHeaderHeight } from "expo-router/react-navigation";
import { KeyboardAvoidingView } from "react-native-keyboard-controller";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { chatRows, delegations } from "@saturn/protocol";
import type { ChatRow, ChatRowOptions, Result, Session } from "@saturn/protocol";
import { call, loadChat, useStore } from "../../../src/store.ts";
import type { Machine } from "../../../src/store.ts";
import { Approval, Assistant, Notice, Reasoning, TaskRow, ToolRow, UserBubble, Work } from "../../../src/chat.tsx";
import { describe } from "../../../src/status.ts";
import { useColors } from "../../../src/theme.ts";
import { HeaderButton, Banner, Button } from "../../../src/ui.tsx";

type Row = ChatRow | { key: string; working: boolean };

/** ACP agents can only be opened in their CLI, or back, when their config says how. */
function canSwitch(s: Session, m: Machine): boolean {
  return !!s.driver && !!s.ref && (s.driver !== "acp" || !!m.agents.find((a) => a.name === s.agent)?.resume);
}

export default function SessionScreen() {
  const { machine, id } = useLocalSearchParams<{ machine: string; id: string }>();
  return <SessionDetail key={JSON.stringify([machine, id])} machine={machine} id={id} />;
}

function useDraft() {
  const {designRevision} = useLocalSearchParams<{designRevision?:string}>();
  const [text, setText] = useState(() => typeof designRevision === "string" ? designPrompt(designRevision) : "");
  const [queue, setQueue] = useState<string[]>([]);
  return { text, setText, queue, setQueue };
}
type Draft = ReturnType<typeof useDraft>;

function SessionDetail({ machine, id }: { machine: string; id: string }) {
  const c = useColors();
  const draft = useDraft();
  const m = useStore((st) => st.machines[machine]);
  const session = m?.sessions[id];
  const chat = m?.chats[id];
  const [error, setError] = useState<string | null>(null);

  const open = m?.conn === "open";
  const isChat = session?.view === "chat";
  useEffect(() => {
    let active = true;
    setError(null);
    if (open && isChat && !chat) loadChat(machine, id).catch((e: Error) => active && setError(e.message));
    return () => {
      active = false;
    };
  }, [open, isChat, !!chat, machine, id]);

  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen options={{ title: session?.title ?? "", headerBackTitle: "Projects",
        headerRight: () => open && session && !m?.via ? <HeaderButton label="Settle" onPress={() =>
          Alert.alert("Settle this thread?", "Save a summary, stop the thread and move it to Settled. Temporary snapshots will be deleted.", [
            { text: "Cancel", style: "cancel" },
            { text: "Settle", onPress: () => void call(machine, "sessions.settle", { id })
              .then(() => router.back(), e => setError(String(e))) }
          ])} /> : null }} />
      {m && m.conn !== "open" && <Banner tone="info" text={m.conn === "connecting" ? `Connecting to ${machine}…` : `${machine} is offline`} />}
      {error && <Banner tone="error" text={error} />}
      {m && !open ? (
        <OfflineChat machine={m} id={id} />
      ) : !session ? (
        <Centered text={m?.conn === "open" ? "This session is gone. It may have been archived." : "Loading…"} />
      ) : !isChat ? (
        <TerminalSession machine={machine} session={session} switchable={!!m && canSwitch(session, m)} />
      ) : !chat?.ready ? (
        <View style={{ flex: 1, justifyContent: "center" }}>
          <ActivityIndicator />
        </View>
      ) : (
        <ChatView machine={machine} id={id} draft={draft} />
      )}
    </View>
  );
}

/** Hub copies never carry approval controls. Keep the draft in the screen while the source reconnects. */
function OfflineChat({ machine, id }: { machine: Machine; id: string }) {
  const c = useColors();
  const hub = machine.via?.hub;
  const environment = machine.via?.environment;
  const connected = useStore((state) => !!hub && state.machines[hub]?.conn === "open");
  const [copy, setCopy] = useState<Result<"hub.history.read"> | null>();
  useEffect(() => {
    let active = true;
    if (connected && hub && environment) {
      call(hub, "hub.history.read", { name: environment, session: id }).then(
        (value) => active && setCopy(value),
        () => active && setCopy(null),
      );
    } else setCopy(null);
    return () => {
      active = false;
    };
  }, [hub, environment, connected, id]);
  const items = copy?.items ?? machine.chats[id]?.items.filter((it) => it.kind === "user" || it.kind === "assistant");
  if (!items?.length)
    return <Centered text={copy === undefined ? "Looking for a saved copy…" : "No saved messages available. Waiting for the connection…"} />;
  return (
    <FlatList
      data={items}
      contentContainerStyle={{ padding: 16, gap: 16 }}
      ListHeaderComponent={
        <Text style={{ color: c.sec }}>Read only · {copy ? "Saved " + new Date(copy.at).toLocaleString() : "Last seen on this phone"}</Text>
      }
      renderItem={({ item }) =>
        item.kind === "user" ? <UserBubble item={item} /> : item.kind === "assistant" ? <Assistant text={item.text} /> : null
      }
    />
  );
}

function Centered({ text, children }: { text: string; children?: React.ReactNode }) {
  const c = useColors();
  return (
    <View style={{ flex: 1, alignItems: "center", justifyContent: "center", padding: 32, gap: 16 }}>
      <Text style={{ color: c.sec, fontSize: 15, textAlign: "center", lineHeight: 21 }}>{text}</Text>
      {children}
    </View>
  );
}

function TerminalSession({ machine, session, switchable }: { machine: string; session: Session; switchable: boolean }) {
  const c = useColors();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const what = describe(session);
  if (!switchable) return <Centered text={`${what} runs in a terminal. The app shows chats; open this one on the desktop.`} />;
  return (
    <Centered text={`${what} runs in its own CLI. Open it as a chat to follow it here; the desktop can switch it back.`}>
      <Button
        label="Open as chat"
        busy={busy}
        onPress={() => {
          setBusy(true);
          call(machine, "sessions.view", { id: session.id, view: "chat" })
            .catch((e: Error) => setError(e.message))
            .finally(() => setBusy(false));
        }}
      />
      {error && <Text style={{ color: c.red }}>{error}</Text>}
    </Centered>
  );
}

function ChatView({ machine, id, draft }: { machine: string; id: string; draft: Draft }) {
  const c = useColors();
  const insets = useSafeAreaInsets();
  const header = useHeaderHeight();
  const chat = useStore((st) => st.machines[machine]!.chats[id]!);
  const sessions = useStore((st) => st.machines[machine]!.sessions);
  const app = useStore((st) => st.machines[machine]!.app);
  const tools = (app.tool_calls as ChatRowOptions["tools"] | undefined) ?? "collapsed";
  const reasoning = (app.reasoning as ChatRowOptions["reasoning"] | undefined) ?? "collapsed";
  const steer = app.while_busy === "steer";

  const tasks = useMemo(() => {
    const kids = Object.values(sessions)
      .filter((s) => s.parentId === id)
      .sort((a, b) => a.createdAt - b.createdAt)
      .map((s) => s.id);
    return delegations(chat.items, kids);
  }, [chat.items, sessions, id]);

  const live = chat.busy && chat.items.length ? chat.items[chat.items.length - 1].id : null;
  const rows = useMemo(() => {
    const out: Row[] = chatRows(chat.items, { tools, reasoning, tasks, live });
    const last = out.at(-1);
    const working = !!last && "work" in last && last.work.some((it) => it.id === live);
    if (!chat.approvals.length && !working && (chat.busy || chat.background)) out.push({ key: "working", working: chat.busy });
    return out.reverse();
  }, [chat.items, chat.busy, chat.background, chat.approvals.length, tools, reasoning, tasks, live]);

  return (
    <KeyboardAvoidingView behavior="padding" keyboardVerticalOffset={header} style={{ flex: 1 }}>
      <FlatList
        inverted
        data={rows}
        keyExtractor={(r) => r.key}
        contentContainerStyle={{ paddingVertical: 12, gap: 14 }}
        keyboardDismissMode="interactive"
        keyboardShouldPersistTaps="handled"
        ListEmptyComponent={<Text style={{ color: c.sec, textAlign: "center", padding: 32, transform: [{ scaleY: -1 }] }}>No messages yet.</Text>}
        renderItem={({ item: r }) => {
          if ("working" in r)
            return (
              <View style={{ flexDirection: "row", gap: 8, paddingHorizontal: 16, alignItems: "center" }}>
                {r.working && <ActivityIndicator size="small" />}
                <Text style={{ color: c.sec }}>{r.working ? "Working…" : `${chat.background} running in the background`}</Text>
              </View>
            );
          if ("work" in r) return <Work items={r.work} machine={machine} live={live} expanded={tools === "expanded"} />;
          const it = r.item;
          const task = tasks.get(it.id);
          if (task) return <TaskRow machine={machine} id={task} />;
          switch (it.kind) {
            case "user":
              return <UserBubble item={it} machine={machine} />;
            case "assistant":
              return <Assistant text={it.text} from={{ machine, session: id, item: it.id }} />;
            case "reasoning":
              return <Reasoning text={it.text} live={it.id === live} expanded={reasoning === "expanded"} />;
            case "tool":
              return <ToolRow item={it} machine={machine} expanded={tools === "expanded"} />;
            case "notice":
              return <Notice text={it.text} tone={it.tone} />;
          }
        }}
      />
      {chat.approvals.map((a) => (
        <View key={a.id} style={{ paddingBottom: 10 }}>
          <Approval machine={machine} id={id} a={a} />
        </View>
      ))}
      <Composer draft={draft} machine={machine} id={id} busy={chat.busy} steer={steer} bottom={insets.bottom} />
    </KeyboardAvoidingView>
  );
}

/** While the agent works a message waits here and goes when it is done; with "steer" in Settings sending also stops the agent. */
function Composer({
  machine,
  id,
  busy,
  steer,
  bottom,
  draft,
}: {
  draft: Draft;
  machine: string;
  id: string;
  busy: boolean;
  steer: boolean;
  bottom: number;
}) {
  const c = useColors();
  const { text, setText, queue, setQueue } = draft;
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const input = useRef<React.ComponentRef<typeof TextInput>>(null);
  const chat = useStore((s) => s.machines[machine]?.chats[id]);
  const driver = useStore((s) => s.machines[machine]?.sessions[id]?.driver);
  const [dismissed, dismiss] = useState(false);
  useEffect(() => { dismiss(false); }, [id, machine, chat?.suggestion]);
  const hint = !busy && !text && !queue.length && !sending && !dismissed && !chat?.approvals.length && chat?.suggestions && chat.suggestion;
  const acceptHint = () => {
    if (!hint) return;
    dismiss(true);
    setText(hint);
    input.current?.focus();
  };
  const toggleHints = () => {
    const enabled = !chat?.suggestions;
    const change = () => void call(machine, "chat.suggestions", { id, enabled }).catch((e: Error) => setError(e.message));
    if (!enabled) return change();
    Alert.alert("Suggest the next message?", "Your agent may use additional plan quota after each reply in this chat. You decide what to send.", [
      { text: "Cancel", style: "cancel" }, { text: "Enable suggestions", onPress: change }
    ]);
  };
  const was = useRef(busy);

  const deliver = async (t: string): Promise<boolean> => {
    setSending(true);
    setError(null);
    try {
      await call(machine, "chat.send", { id, text: t });
      return true;
    } catch (e) {
      setError((e as Error).message);
      return false;
    } finally {
      setSending(false);
    }
  };

  useEffect(() => {
    const done = was.current && !busy;
    was.current = busy;
    if (!done || !queue.length || sending) return;
    const [next, ...rest] = queue;
    setQueue(rest);
    void deliver(next).then((ok) => !ok && setQueue((q) => [next, ...q]));
  }, [busy]);

  const send = async () => {
    const t = text.trim();
    if (!t || sending) return;
    if (busy || queue.length) {
      setQueue([...queue, t]);
      setText("");
      if (steer && busy) void call(machine, "chat.interrupt", { id }).catch(() => {});
      return;
    }
    if (await deliver(t)) setText((current) => (current === text ? "" : current));
  };

  const stop = () => void call(machine, "chat.interrupt", { id }).catch((e: Error) => setError(e.message));

  return (
    <View style={[st.composer, { borderTopColor: c.sep, paddingBottom: Math.max(bottom, 8), backgroundColor: c.bg }]}>
      {error && <Text style={{ color: c.red, fontSize: 13, paddingHorizontal: 4 }}>{error}</Text>}
      {queue.map((q, i) => (
        <View key={i} style={[st.queued, { backgroundColor: c.fill }]}>
          <Text numberOfLines={1} style={{ color: c.sec, flex: 1, fontSize: 14 }}>
            Waiting: {q}
          </Text>
          {!busy && !sending && i === 0 && (
            <Pressable
              accessibilityRole="button"
              onPress={async () => {
                if (await deliver(q)) setQueue((pending) => pending.slice(1));
              }}
            >
              <Text style={{ color: c.acc }}>Send now</Text>
            </Pressable>
          )}
          <Pressable disabled={sending} onPress={() => setQueue(queue.filter((_, j) => j !== i))} hitSlop={8} accessibilityLabel="Remove from queue">
            <Text style={{ color: c.ter, fontSize: 16 }}>✕</Text>
          </Pressable>
        </View>
      ))}
      {hint ? (
        <View style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 6 }}>
          <Pressable accessibilityRole="button" style={{ flex: 1 }} onPress={acceptHint}><Text style={{ color: c.text }}>{hint}</Text></Pressable>
          <Pressable accessibilityLabel="Dismiss suggestion" hitSlop={8} onPress={() => dismiss(true)}><Text style={{ color: c.ter }}>✕</Text></Pressable>
        </View>
      ) : null}
      <Dictation
        key={JSON.stringify([machine, id])}
        machine={machine}
        insert={(words) => setText((t) => (t.trim() ? t.trimEnd() + " " + words : words))}
      />
      <View style={[st.capsule, { backgroundColor: c.card, borderColor: c.sep }]}>
        {(driver === "claude" || driver === "codex") && (
          <Pressable accessibilityRole="switch" accessibilityState={{checked: !!chat?.suggestions}} accessibilityLabel="Suggest next prompt"
            disabled={busy || sending} onPress={toggleHints} style={{padding: 10}}>
            <Text style={{color: chat?.suggestions ? c.text : c.ter, fontSize: 18}}>{chat?.suggestions ? "✦" : "✧"}</Text>
          </Pressable>
        )}
        <TextInput
          ref={input}
          value={text}
          onChangeText={(value) => hint && value === " " ? acceptHint() : setText(value)}
          multiline
          placeholder={busy ? (steer ? "Sending stops the agent and sends this…" : "Waits until the agent is done…") : "Message"}
          placeholderTextColor={c.ter}
          style={[st.input, { color: c.text }]}
          accessibilityLabel="Message"
        />
        {busy && !text.trim() ? (
          <Pressable onPress={stop} style={[st.send, { backgroundColor: c.fill }]} accessibilityRole="button" accessibilityLabel="Stop the agent">
            <View style={{ width: 11, height: 11, borderRadius: 2, backgroundColor: c.text }} />
          </Pressable>
        ) : (
          <Pressable
            onPress={() => void send()}
            disabled={!text.trim() || sending}
            style={[st.send, { backgroundColor: text.trim() ? c.acc : c.fill }]}
            accessibilityRole="button"
            accessibilityLabel={busy ? "Queue" : "Send"}
          >
            <Text style={{ color: text.trim() ? c.onAcc : c.ter, fontSize: 18, fontWeight: "700", marginTop: -2 }}>↑</Text>
          </Pressable>
        )}
      </View>
    </View>
  );
}

const st = StyleSheet.create({
  composer: { borderTopWidth: StyleSheet.hairlineWidth, paddingHorizontal: 10, paddingTop: 8, gap: 6 },
  capsule: {
    flexDirection: "row",
    alignItems: "flex-end",
    borderRadius: 22,
    borderWidth: StyleSheet.hairlineWidth,
    paddingLeft: 14,
    paddingRight: 5,
    paddingVertical: 5,
  },
  input: { flex: 1, fontSize: 16, maxHeight: 140, paddingTop: 7, paddingBottom: 7 },
  send: { width: 34, height: 34, borderRadius: 17, alignItems: "center", justifyContent: "center" },
  queued: { flexDirection: "row", alignItems: "center", gap: 8, borderRadius: 10, paddingHorizontal: 10, paddingVertical: 6 },
});
