import { useEffect, useMemo, useState } from "react";
import { ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import * as SecureStore from "expo-secure-store";
import { DEFAULT_ACCESS } from "@saturn/protocol";
import type { Access, Session } from "@saturn/protocol";
import { call, useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Choice, HeaderButton, Label } from "../src/ui.tsx";

const ACCESS: { value: Access; label: string }[] = [
  { value: "ask", label: "Ask first" },
  { value: "auto", label: "Auto" },
  { value: "full", label: "Full access" },
];

const LAST = "saturn.new";

interface Last {
  machine: string;
  projectId: string;
  agent: string;
  model: string;
}

/** Starts a chat; a CLI in a terminal is the desktop's, since the app has no terminal. */
export default function NewSession() {
  const c = useColors();
  const params = useLocalSearchParams<{ machine?: string; settled?: string }>();
  const [previous, setPrevious] = useState<Session>();
  const machines = useStore((s) => s.machines);
  const online = Object.values(machines).filter((m) => m.conn === "open");
  const [machine, setMachine] = useState(params.machine ?? online[0]?.pairing.name ?? "");
  const m = machines[machine];
  const [projectId, setProjectId] = useState("");
  const [agent, setAgent] = useState("");
  const [model, setModel] = useState("");
  const [access, setAccess] = useState<Access>(DEFAULT_ACCESS);
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // An agent that is not installed on the machine cannot be installed from the phone either.
  const agents = useMemo(() => (m?.agents ?? []).filter((a) => a.chat && a.installed !== false), [m?.agents]);
  const def = agents.find((a) => a.name === agent);

  // The last choices, or the agent and model fixed in the desktop's Settings › Thread.
  useEffect(() => {
    if (params.settled) {
      let active = true;
      void call(machine, "sessions.list", { archived: true }).then(
        (list) => {
          if (!active) return;
          const s = list.find((x) => x.id === params.settled);
          if (!s?.summaryPath || !m?.projects.some((p) => p.id === s.projectId)) {
            setError("This summary or project is no longer available.");
            return;
          }
          setPrevious(s);
          setProjectId(s.projectId);
          setPrompt("Continue from the attached summary of " + s.title + ". ");
          if (agents.some((a) => a.name === s.agent)) {
            setAgent(s.agent!);
            setModel(s.model ?? "");
          }
        },
        (e) => active && setError(String(e)),
      );
      return () => {
        active = false;
      };
    }
    void SecureStore.getItemAsync(LAST).then((raw) => {
      let last: Last | null = null;
      try {
        last = raw ? (JSON.parse(raw) as Last) : null;
      } catch {}
      if (last && machines[last.machine]?.conn === "open") setMachine(last.machine);
      const app = machines[last?.machine ?? machine]?.app ?? {};
      if (app.new_session === "fixed" && typeof app.default_agent === "string" && app.default_agent) {
        setAgent(app.default_agent);
        setModel(typeof app.default_model === "string" ? app.default_model : "");
      } else if (last) {
        setAgent(last.agent);
        setModel(last.model);
      }
      if (last) setProjectId(last.projectId);
    });
  }, []);

  useEffect(() => {
    if (!m) return;
    if (!m.projects.some((p) => p.id === projectId)) setProjectId(m.projects[0]?.id ?? "");
    if (!agents.some((a) => a.name === agent)) setAgent(agents[0]?.name ?? "");
  }, [m, agents]);

  useEffect(() => {
    if (def && model && def.models.length && !def.models.includes(model)) setModel("");
  }, [agent]);

  const ready =
    (!params.settled || (previous?.projectId === projectId && !!previous?.summaryPath)) &&
    !busy &&
    !!m &&
    m.conn === "open" &&
    !!projectId &&
    !!agent &&
    !!prompt.trim();
  const go = async () => {
    if (!ready) return;
    setBusy(true);
    setError(null);
    try {
      const s = await call(machine, "compose.start", {
        projectId,
        agent,
        model,
        prompt,
        view: "chat",
        access,
        branch: previous?.branch ?? undefined,
        attachments: previous?.summaryPath
          ? [{ kind: "file", label: "Settled: " + previous.title, value: previous.summaryPath }]
          : undefined,
      });
      void SecureStore.setItemAsync(LAST, JSON.stringify({ machine, projectId, agent, model } satisfies Last));
      router.dismiss();
      router.push({ pathname: "/session/[machine]/[id]", params: { machine, id: s.id } });
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen
        options={{
          headerLeft: () => <HeaderButton label="Cancel" onPress={() => router.back()} />,
          headerRight: () => <HeaderButton label={busy ? "Starting…" : "Start"} bold disabled={!ready} onPress={() => void go()} />,
        }}
      />
      {error && <Banner tone="error" text={error} />}
      <ScrollView contentContainerStyle={{ padding: 16, paddingBottom: 48 }} keyboardShouldPersistTaps="handled">
        <TextInput
          editable={!params.settled || !!previous}
          value={prompt}
          onChangeText={setPrompt}
          multiline
          autoFocus
          placeholder="What should the agent do?"
          placeholderTextColor={c.ter}
          style={[s.prompt, { color: c.text, backgroundColor: c.card, borderColor: c.sep }]}
          accessibilityLabel="Prompt"
        />
        {!params.settled && online.length > 1 && (
          <>
            <Label text="Machine" />
            <Choice options={online.map((x) => ({ value: x.pairing.name, label: x.pairing.name }))} value={machine} onChange={setMachine} />
          </>
        )}
        <Label text="Project" />
        {params.settled ? (
          <Text style={{ color: c.sec }}>
            {previous ? machine + " · " + m?.projects.find((p) => p.id === projectId)?.name + " · Summary attached" : "Loading summary…"}
          </Text>
        ) : m?.projects.length ? (
          <Choice options={m.projects.map((p) => ({ value: p.id, label: p.name }))} value={projectId} onChange={setProjectId} />
        ) : (
          <Text style={{ color: c.sec }}>No projects on {machine || "this machine"} yet. Add one on the desktop.</Text>
        )}
        <Label text="Agent" />
        {agents.length ? (
          <Choice options={agents.map((a) => ({ value: a.name, label: a.name }))} value={agent} onChange={setAgent} />
        ) : (
          <Text style={{ color: c.sec }}>No agent on this machine can run as a chat.</Text>
        )}
        {!!def?.models.length && (
          <>
            <Label text="Model" />
            <Choice
              options={[{ value: "", label: "Default" }, ...def.models.map((x) => ({ value: x, label: x }))]}
              value={model}
              onChange={setModel}
            />
          </>
        )}
        <Label text="Access" />
        <Choice options={ACCESS} value={access} onChange={setAccess} />
        <Text style={{ color: c.ter, fontSize: 13, marginTop: 8, lineHeight: 18 }}>
          {access === "ask"
            ? "Works in the checkout and asks before anything else."
            : access === "auto"
              ? "The agent's own reviewer approves safe actions; you are asked when it is unsure."
              : "Runs commands and edits files without asking."}
        </Text>
      </ScrollView>
    </View>
  );
}

const s = StyleSheet.create({
  prompt: { minHeight: 120, borderRadius: 12, borderWidth: StyleSheet.hairlineWidth, padding: 12, fontSize: 16, textAlignVertical: "top" },
});
