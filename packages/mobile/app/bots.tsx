import { useEffect, useState } from "react";
import { Alert, ScrollView, Text, TextInput, View } from "react-native";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { useIsFocused } from "expo-router/react-navigation";
import { botSchedules, newBot, orchestratorName, type Bot, type BotProfile } from "@saturn/protocol";
import { useColors } from "../src/theme.ts";
import { call, useStore } from "../src/store.ts";
import { Banner, Button, Choice, HeaderButton, Label } from "../src/ui.tsx";

export default function Bots() {
  const { machine } = useLocalSearchParams<{ machine: string }>();
  const c = useColors();
  const focused = useIsFocused();
  const m = useStore((s) => s.machines[machine]);
  const [bots, setBots] = useState<Bot[]>([]);
  const [draft, setDraft] = useState<BotProfile>();
  const [tasks, setTasks] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [rev, refresh] = useState(0);
  const projects = m?.projects.filter((p) => p.id !== "wiki") ?? [];
  const agents = m?.agents.filter((a) => a.chat && a.installed !== false) ?? [];
  const online = m?.conn === "open";
  useEffect(() => {
    if (!online || !focused) return;
    let active = true;
    call(machine, "bots.list", {}).then(
      (list) => {
        if (active) {
          setBots(list);
          setError("");
        }
      },
      (e) => active && setError(String(e)),
    );
    return () => {
      active = false;
    };
  }, [machine, online, focused, rev]);
  async function act(work: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await work();
      refresh((n) => n + 1);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  const input = {
    color: c.text,
    backgroundColor: c.code,
    borderColor: c.sep,
    borderWidth: 1,
    borderRadius: 12,
    padding: 12,
    fontSize: 16,
    minHeight: 46,
  };
  const patch = (change: Partial<BotProfile>) => setDraft((d) => d && { ...d, ...change });
  const open = (id: string) => router.push({ pathname: "/session/[machine]/[id]", params: { machine, id } });
  const field = (key: "name" | "instructions" | "memory" | "model" | "task", label: string, multi = false) => (
    <>
      <Label text={label} />
      <TextInput
        accessibilityLabel={label}
        value={draft?.[key]}
        onChangeText={(value) => patch({ [key]: value })}
        style={[input, multi && { minHeight: 90, textAlignVertical: "top" }]}
        multiline={multi}
      />
    </>
  );
  return (
    <ScrollView
      keyboardShouldPersistTaps="handled"
      automaticallyAdjustKeyboardInsets
      contentContainerStyle={{ padding: 16, paddingBottom: 60, gap: 12 }}
    >
      <Stack.Screen
        options={{
          title: draft ? (draft.id ? "Edit bot" : "New bot") : "Bots",
          headerRight: () =>
            draft ? (
              <HeaderButton label="Cancel" disabled={busy} onPress={() => setDraft(undefined)} />
            ) : (
              <HeaderButton
                label="+ New"
                disabled={!online || !agents.length || busy}
                onPress={() => setDraft(newBot(projects[0]?.id ?? "", agents[0].name))}
              />
            ),
        }}
      />
      <Text style={{ color: c.sec }}>
        {machine} · {online ? "Ask permissions" : "Offline"}
      </Text>
      {!!error && <Banner tone="error" text={error} />}
      {draft ? (
        <View>
          {field("name", "Name")}
          <Label text="Role" />
          <Choice
            value={draft.orchestrator ? "orchestrator" : "bot"}
            options={[
              ...(projects.length ? [{ value: "bot", label: "Bot" }] : []),
              { value: "orchestrator", label: "Orchestrator" },
            ]}
            onChange={(role) =>
              patch(
                role === "orchestrator"
                  ? { orchestrator: true, name: draft.name || orchestratorName }
                  : { orchestrator: false, projectId: projects.some((p) => p.id === draft.projectId) ? draft.projectId : projects[0].id },
              )
            }
          />
          {draft.orchestrator && (
            <Text style={{ color: c.sec, marginTop: 8 }}>
              Can read every chat on this machine and, when it is a Hub, on all machines it connects to. It can start and stop chats, send
              messages and answer approvals after you confirm each action in its thread.
            </Text>
          )}
          {!draft.orchestrator && (
            <>
              <Label text="Project" />
              {bots.some((b) => b.id === draft.id && !b.orchestrator) ? (
                <Text style={{ color: c.text }}>{projects.find((p) => p.id === draft.projectId)?.name ?? "Missing project"}</Text>
              ) : (
                <Choice
                  value={draft.projectId}
                  options={projects.map((p) => ({ value: p.id, label: p.name }))}
                  onChange={(projectId) => patch({ projectId })}
                />
              )}
            </>
          )}
          <Label text="Agent" />
          <Choice
            value={draft.agent}
            options={agents.map((a) => ({ value: a.name, label: a.name }))}
            onChange={(agent) => patch({ agent, model: "" })}
          />
          {field("model", "Model (optional)")}
          {field("instructions", draft.orchestrator ? "Instructions (optional)" : "Instructions", true)}
          {field("memory", "Memory · sent with every run", true)}
          {field("task", "Default task", true)}
          <Label text="Schedule" />
          <Choice
            value={String(draft.intervalHours)}
            options={botSchedules.map((s) => ({ label: s.label, value: String(s.hours) }))}
            onChange={(hours) => patch({ intervalHours: Number(hours) })}
          />
          <Text style={{ color: c.sec, marginVertical: 16 }}>
            Scheduled runs use your agent plan while the server is online, even with the app closed.
          </Text>
          <Button
            label="Save bot"
            busy={busy}
            disabled={!online || !draft.name.trim() || (!draft.orchestrator && !draft.instructions.trim()) || (!!draft.intervalHours && !draft.task.trim())}
            onPress={() =>
              void act(async () => {
                await call(machine, "bots.save", draft);
                setDraft(undefined);
              })
            }
          />
          {draft.id && (
            <View style={{ marginTop: 12 }}>
              <Button
                label="Delete bot"
                kind="danger"
                disabled={busy || !online}
                onPress={() =>
                  Alert.alert("Delete bot?", "Removes its memory and schedule. Existing threads remain.", [
                    { text: "Cancel", style: "cancel" },
                    {
                      text: "Delete",
                      style: "destructive",
                      onPress: () =>
                        void act(async () => {
                          await call(machine, "bots.delete", { id: draft.id! });
                          setDraft(undefined);
                        }),
                    },
                  ])
                }
              />
            </View>
          )}
        </View>
      ) : (
        <>
          {!bots.length && online && !error && (
            <Text style={{ color: c.sec }}>
              {agents.length ? "Create a bot with + New." : "Install a chat agent on this machine first."}
            </Text>
          )}
          {bots.map((b) => (
            <View key={b.id} style={{ padding: 16, backgroundColor: c.card, borderRadius: 16, gap: 12 }}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
                <Text style={{ flex: 1, fontSize: 19, fontWeight: "600", color: c.text }}>{b.name}</Text>
                <HeaderButton label="Edit" disabled={busy} onPress={() => setDraft(b)} />
              </View>
              <Text style={{ color: c.sec }}>
                {b.orchestrator ? "Orchestrator · All sessions" : (projects.find((p) => p.id === b.projectId)?.name ?? "Missing project")} · {b.agent} ·{" "}
                {botSchedules.find((s) => s.hours === b.intervalHours)?.label}
              </Text>
              <Text numberOfLines={4} style={{ color: c.text, lineHeight: 21 }}>
                {b.instructions}
              </Text>
              {!!b.nextRun && <Text style={{ color: c.sec }}>Next run · {new Date(b.nextRun).toLocaleString()}</Text>}
              {!!b.lastError && <Banner tone="error" text={b.lastError} />}
              <TextInput
                multiline
                accessibilityLabel={"Task for " + b.name}
                style={input}
                placeholder={b.task || "Give this bot a task…"}
                placeholderTextColor={c.ter}
                value={tasks[b.id] ?? ""}
                onChangeText={(v) => setTasks((old) => ({ ...old, [b.id]: v }))}
              />
              <Button
                label="Run bot"
                disabled={busy || !online || !(tasks[b.id]?.trim() || b.task.trim())}
                onPress={() =>
                  void act(async () => {
                    const s = await call(machine, "bots.run", { id: b.id, task: tasks[b.id] });
                    setTasks((old) => ({ ...old, [b.id]: "" }));
                    open(s.id);
                  })
                }
              />
              <Button
                kind="plain"
                label="Talk"
                disabled={!online}
                onPress={() => router.push({ pathname: "/voice", params: { machine, bot: b.id } })}
              />
              {!!m?.sessions[b.threads[0]] && <Button kind="plain" label="Open latest thread" onPress={() => open(b.threads[0])} />}
            </View>
          ))}
        </>
      )}
    </ScrollView>
  );
}
