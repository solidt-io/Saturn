import { useEffect, useMemo, useRef, useState } from "react";
import { AppState, FlatList, Modal, Pressable, ScrollView, Text, TextInput, View } from "react-native";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { useIsFocused } from "expo-router/react-navigation";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useKeepAwake } from "expo-keep-awake";
import { ExpoSpeechRecognitionModule as recognizer } from "expo-speech-recognition";
import type { Bot } from "@saturn/protocol";
import { Approval } from "../src/chat.tsx";
import {
  canDownload,
  downloadLanguage,
  languageName,
  loadLanguages,
  loadVoiceSettings,
  phoneEars,
  phoneMouth,
  recognizesOffline,
  saveVoiceSettings,
  speaks,
} from "../src/phoneVoice.ts";
import type { Languages, VoiceSettings } from "../src/phoneVoice.ts";
import { call, loadChat, useStore } from "../src/store.ts";
import type { Machine } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button, Choice, HeaderButton } from "../src/ui.tsx";
import { Voice } from "../src/voice.ts";
import type { Phase, VoiceState } from "../src/voice.ts";

interface Found {
  machine: string;
  bot: Bot;
}

const phases: Record<Phase, { title: string; hint: string }> = {
  paused: { title: "Paused", hint: "Tap to talk" },
  listening: { title: "Listening", hint: "Tap to pause" },
  sending: { title: "Sending…", hint: "" },
  thinking: { title: "Working…", hint: "Tap to stop and talk" },
  speaking: { title: "Speaking", hint: "Tap to cut in" },
};

/** The bot in the link, or else the first orchestrator on a machine paired with this phone. */
function useBot(): { found?: Found; missing: boolean; error: string; online: string } {
  const { machine, bot } = useLocalSearchParams<{ machine?: string; bot?: string }>();
  const online = useStore((s) =>
    Object.values(s.machines)
      .filter((m) => !m.via && m.conn === "open" && (!machine || m.pairing.name === machine))
      .map((m) => m.pairing.name)
      .join("\n"),
  );
  const [state, setState] = useState<{ found?: Found; missing: boolean; error: string }>({ missing: false, error: "" });
  useEffect(() => {
    if (!online || state.found) return;
    let active = true;
    void Promise.allSettled(
      online.split("\n").map(async (name) => (await call(name, "bots.list", {})).map((b): Found => ({ machine: name, bot: b }))),
    ).then((lists) => {
      if (!active) return;
      const found = lists.flatMap((l) => (l.status === "fulfilled" ? l.value : [])).find((f) => (bot ? f.bot.id === bot : f.bot.orchestrator));
      const failed = lists.find((l) => l.status === "rejected");
      setState({ found, missing: !found, error: !found && failed ? String(failed.reason) : "" });
    });
    return () => {
      active = false;
    };
  }, [online, bot, state.found]);
  return { ...state, online };
}

function thread(m: Machine | undefined, bot: Bot): string | undefined {
  return bot.threads.find((id) => {
    const s = m?.sessions[id];
    return s && s.view === "chat" && !s.archived && !s.settledAt;
  });
}

export default function VoiceScreen() {
  const c = useColors();
  const { found, missing, error, online } = useBot();
  const loaded = useStore((s) => !!found && !!s.machines[found.machine]?.hello);
  const [settings, setSettings] = useState<VoiceSettings>();
  const [languages, setLanguages] = useState<Languages>();
  const [fresh, setFresh] = useState(0);
  useEffect(() => {
    void loadVoiceSettings().then(setSettings);
    void loadLanguages().then(setLanguages);
  }, []);
  if (found && loaded && settings && languages)
    return (
      <Conversation
        key={fresh}
        {...found}
        fresh={fresh > 0}
        restart={() => setFresh((n) => n + 1)}
        settings={settings}
        languages={languages}
        change={(s) => {
          setSettings(s);
          void saveVoiceSettings(s);
        }}
        reload={() => void loadLanguages().then(setLanguages)}
      />
    );
  return (
    <View style={{ flex: 1, justifyContent: "center", padding: 24, gap: 20, backgroundColor: c.bg }}>
      <Text style={{ color: c.sec, fontSize: 16, lineHeight: 23, textAlign: "center" }}>
        {error || (missing ? "No orchestrator yet. Create a bot with the Orchestrator role on your Hub, then talk to it here." : "Connecting…")}
      </Text>
      {missing &&
        online
          .split("\n")
          .filter(Boolean)
          .map((name) => (
            <Button key={name} kind="plain" label={`Bots on ${name}`} onPress={() => router.push({ pathname: "/bots", params: { machine: name } })} />
          ))}
    </View>
  );
}

function Conversation({
  machine,
  bot,
  fresh,
  restart,
  settings,
  languages,
  change,
  reload,
}: Found & {
  fresh: boolean;
  restart: () => void;
  settings: VoiceSettings;
  languages: Languages;
  change: (s: VoiceSettings) => void;
  reload: () => void;
}) {
  useKeepAwake();
  const c = useColors();
  const inset = useSafeAreaInsets();
  const focused = useIsFocused();
  const m = useStore((s) => s.machines[machine]);
  const [id, setId] = useState(() => (fresh ? undefined : thread(m, bot)));
  const chat = id ? m?.chats[id] : undefined;
  const online = m?.conn === "open";
  const [error, setError] = useState("");
  const [picking, setPicking] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [state, setState] = useState<VoiceState>({ phase: "paused", partial: "", heard: "", error: null });

  const now = useRef({ id, settings, languages });
  now.current = { id, settings, languages };
  const [voice, setVoice] = useState<Voice>();
  useEffect(() => {
    const ears = phoneEars(() => now.current.settings.online);
    const v = new Voice(
      ears,
      phoneMouth(() => now.current.languages.voices),
      {
        async send(text) {
          const { id } = now.current;
          if (id) await call(machine, "chat.send", { id, text });
          else {
            const s = await call(machine, "bots.run", { id: bot.id, task: text });
            now.current.id = s.id;
            setId(s.id);
          }
        },
        async interrupt() {
          const { id } = now.current;
          if (id) await call(machine, "chat.interrupt", { id });
        },
      },
      now.current.settings.lang,
      setState,
    );
    setVoice(v);
    return () => {
      v.pause();
      ears.close();
    };
  }, [machine, bot.id]);

  useEffect(() => {
    if (!online || !id || chat) return;
    let active = true;
    loadChat(machine, id).then(
      () => active && setError(""),
      (e) => active && setError(String(e)),
    );
    return () => {
      active = false;
    };
  }, [online, id, !!chat, machine]);

  useEffect(() => {
    if (chat?.ready) voice?.update(chat);
  }, [voice, chat]);
  useEffect(() => voice?.setLang(settings.lang), [voice, settings.lang]);

  const offline = recognizesOffline(languages, settings.lang);
  const usable = settings.online || offline;
  async function tap() {
    if (!voice || (voice.state.phase === "paused" && (!usable || !online))) return;
    if (voice.state.phase === "paused" && !(await recognizer.requestMicrophonePermissionsAsync()).granted) {
      setError("Allow microphone access to talk.");
      return;
    }
    setError("");
    if (AppState.currentState === "active") voice.tap();
  }

  // Starts listening by itself once, so a phone in a car holder needs one tap from the home screen.
  const started = useRef(false);
  const ready = !!voice && online && usable && focused && (!id || !!chat?.ready);
  useEffect(() => {
    if (!ready || started.current) return;
    started.current = true;
    void tap();
  }, [ready]);
  useEffect(() => {
    if (!focused) voice?.pause();
    const sub = AppState.addEventListener("change", (s) => s === "background" && voice?.pause());
    return () => sub.remove();
  }, [focused, voice]);
  useEffect(() => {
    if (!usable && voice?.state.phase === "listening") voice.pause();
  }, [usable]);

  const reply = useMemo(() => chat?.items.findLast((it) => it.kind === "assistant"), [chat?.items]);
  const { title, hint } = phases[state.phase];
  const live = state.phase === "listening" || state.phase === "speaking";
  return (
    <View style={{ flex: 1, backgroundColor: c.bg, paddingBottom: Math.max(inset.bottom, 12) }}>
      <Stack.Screen options={{ title: bot.name, headerRight: () => <HeaderButton label="New" onPress={restart} /> }} />
      {!online && <Banner tone="info" text={`${machine} is offline`} />}
      {!!(error || state.error) && <Banner tone="error" text={error || state.error || ""} />}
      <Pressable
        onPress={() => void tap()}
        accessibilityRole="button"
        accessibilityLabel={hint ? `${title}. ${hint}` : title}
        style={{ flex: 1, alignItems: "center", justifyContent: "center", gap: 18, padding: 24 }}
      >
        <View
          style={{
            width: 190,
            height: 190,
            borderRadius: 95,
            alignItems: "center",
            justifyContent: "center",
            backgroundColor: live ? c.acc : c.fill,
          }}
        >
          <Text style={{ color: live ? c.onAcc : c.text, fontSize: 24, fontWeight: "600" }}>{title}</Text>
        </View>
        <Text style={{ color: c.sec, fontSize: 17 }}>{hint}</Text>
        <Text numberOfLines={3} style={{ color: c.text, fontSize: 20, textAlign: "center", lineHeight: 28 }}>
          {state.partial || state.heard}
        </Text>
      </Pressable>
      {state.phase === "paused" && !!state.error && !!state.heard && (
        <View style={{ paddingHorizontal: 16, paddingBottom: 12 }}>
          <Button kind="plain" label="Send again" disabled={!online} onPress={() => voice?.retry()} />
        </View>
      )}
      <ScrollView style={{ flexGrow: 0, maxHeight: "38%" }} contentContainerStyle={{ paddingHorizontal: 16, gap: 12 }}>
        {id && chat?.approvals.map((a) => <Approval key={a.id} machine={machine} id={id} a={a} />)}
        {reply?.kind === "assistant" && <Text style={{ color: c.sec, fontSize: 16, lineHeight: 23 }}>{reply.text}</Text>}
        {!usable && (
          <Text style={{ color: c.text, fontSize: 15, lineHeight: 21 }}>
            This phone has no offline recognition for {languageName(settings.lang)}. Download it, or allow online recognition, which can send
            your voice to the phone's speech service.
          </Text>
        )}
        {!offline && canDownload && (
          <Button
            kind="plain"
            label="Download for offline use"
            busy={downloading}
            onPress={() => {
              setDownloading(true);
              downloadLanguage(settings.lang)
                .then((done) => {
                  setError(done ? "" : "The phone downloads the language in its own time. Come back when it is done.");
                  reload();
                })
                .catch((e) => setError(String(e)))
                .finally(() => setDownloading(false));
            }}
          />
        )}
        {!speaks(languages, settings.lang) && (
          <Text style={{ color: c.orange, fontSize: 15 }}>
            This phone has no voice for {languageName(settings.lang)}. Install one in its text-to-speech settings.
          </Text>
        )}
      </ScrollView>
      <View style={{ padding: 16, paddingBottom: 4, gap: 12 }}>
        <Choice
          value={settings.online ? "online" : "device"}
          options={[
            { value: "device", label: "On device" },
            { value: "online", label: "Online allowed" },
          ]}
          onChange={(v) => change({ ...settings, online: v === "online" })}
        />
        <Button kind="plain" label={languageName(settings.lang)} onPress={() => setPicking(true)} />
      </View>
      <LanguagePicker
        open={picking}
        languages={languages}
        close={() => setPicking(false)}
        pick={(lang) => {
          change({ ...settings, lang });
          setPicking(false);
        }}
      />
    </View>
  );
}

function LanguagePicker(p: { open: boolean; languages: Languages; close: () => void; pick: (lang: string) => void }) {
  const c = useColors();
  const inset = useSafeAreaInsets();
  const [query, setQuery] = useState("");
  const typed = query.trim();
  const shown = p.languages.all.filter((l) => languageName(l).toLowerCase().includes(typed.toLowerCase()));
  // Older phones do not list what they recognize, so a language tag can also be typed.
  if (!shown.length && /^[a-z]{2,3}(-[a-z0-9]{2,8})*$/i.test(typed)) shown.push(typed);
  return (
    <Modal visible={p.open} animationType="slide" onRequestClose={p.close}>
      <View style={{ flex: 1, backgroundColor: c.bg, paddingTop: inset.top + 12, paddingHorizontal: 16, gap: 12 }}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 14 }}>
          <TextInput
            value={query}
            onChangeText={setQuery}
            autoCapitalize="none"
            autoCorrect={false}
            placeholder="Language or tag, e.g. pt-BR"
            placeholderTextColor={c.ter}
            accessibilityLabel="Find a language"
            style={{ flex: 1, color: c.text, backgroundColor: c.card, borderRadius: 12, padding: 12, fontSize: 16 }}
          />
          <HeaderButton label="Cancel" onPress={p.close} />
        </View>
        <FlatList
          data={shown}
          keyExtractor={(l) => l}
          keyboardShouldPersistTaps="handled"
          contentContainerStyle={{ paddingBottom: inset.bottom + 12 }}
          renderItem={({ item }) => (
            <Pressable accessibilityRole="button" onPress={() => p.pick(item)} style={{ paddingVertical: 14, flexDirection: "row", gap: 12 }}>
              <Text style={{ flex: 1, color: c.text, fontSize: 17 }}>{languageName(item)}</Text>
              {recognizesOffline(p.languages, item) && <Text style={{ color: c.sec, fontSize: 14 }}>On device</Text>}
            </Pressable>
          )}
        />
      </View>
    </Modal>
  );
}
