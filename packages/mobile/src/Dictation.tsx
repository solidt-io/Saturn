import { useEffect, useRef, useState } from "react";
import { ExpoSpeechRecognitionModule as speech, useSpeechRecognitionEvent } from "expo-speech-recognition";
import { Platform, AppState, Text, View } from "react-native";
import { RecordingPresets, requestRecordingPermissionsAsync, setAudioModeAsync, useAudioRecorder } from "expo-audio";
import { File } from "expo-file-system";
import { useIsFocused } from "expo-router/react-navigation";
import { call, useStore } from "./store.ts";
import { HeaderButton } from "./ui.tsx";
import { useColors } from "./theme.ts";

function erase(uri?: string | null) {
  if (!uri) return;
  try {
    const file = new File(uri);
    if (file.exists) file.delete();
  } catch {}
}

export function Dictation({ machine, insert }: { machine: string; insert: (words: string) => void }) {
  const c = useColors();
  const hub = useStore((s) => s.machines[machine]?.via?.hub);
  const focused = useIsFocused();
  const recorder = useAudioRecorder({ ...RecordingPresets.HIGH_QUALITY, numberOfChannels: 1, bitRate: 96000 });
  const [phase, setPhase] = useState<"idle" | "options" | "local" | "starting" | "recording" | "stopping" | "review" | "sending">("idle");
  const [error, setError] = useState("");
  const file = useRef<string | null>(null);
  const generation = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const recording = useRef(false);
  const local = useRef(false);
  const [language, setLanguage] = useState<"auto" | "da" | "en">("auto");
  const [partial, setPartial] = useState("");
  useSpeechRecognitionEvent("result", (e) => {
    if (!local.current) return;
    const words = e.results[0]?.transcript ?? "";
    if (e.isFinal && words.trim()) {
      insert(words.trim());
      setPartial("");
    } else setPartial(words);
  });
  useSpeechRecognitionEvent("error", (e) => {
    if (!local.current) return;
    setError(e.message || "Install the offline speech model for this language.");
    endLocal();
  });
  useSpeechRecognitionEvent("end", () => {
    if (local.current) endLocal();
  });
  function endLocal() {
    local.current = false;
    clearTimeout(timer.current);
    setPartial("");
    setPhase("idle");
  }
  async function onDevice(lang: string) {
    const run = ++generation.current;
    setError("");
    setPhase("starting");
    try {
      // The native Android bridge uses the dedicated local recognizer from API 33.
      if ((Platform.OS === "android" && Number(Platform.Version) < 33) || !speech.supportsOnDeviceRecognition())
        throw new Error("On-device speech is unavailable here.");
      if (!(await speech.requestMicrophonePermissionsAsync()).granted) throw new Error("Allow microphone access for dictation.");
      if (run !== generation.current) return;
      local.current = true;
      setPhase("local");
      speech.start({ lang, requiresOnDeviceRecognition: true, interimResults: true, continuous: false });
      timer.current = setTimeout(() => {
        if (local.current) speech.stop();
      }, 60000);
    } catch (e) {
      if (run === generation.current) {
        endLocal();
        setError(String(e));
      }
    }
  }
  function discard() {
    if (local.current) {
      endLocal();
      speech.abort();
    }
    generation.current++;
    clearTimeout(timer.current);
    erase(file.current);
    file.current = null;
    if (recording.current) {
      recording.current = false;
      const uri = recorder.uri;
      void recorder
        .stop()
        .catch(() => {})
        .finally(() => {
          erase(uri);
          void setAudioModeAsync({ allowsRecording: false }).catch(() => {});
        });
    }
    setPhase("idle");
  }
  useEffect(() => {
    if (!focused) {
      discard();
      return;
    }
    const sub = AppState.addEventListener("change", (state) => {
      if (state === "background") discard();
    });
    return () => {
      sub.remove();
      discard();
    };
  }, [focused, recorder]);
  async function start() {
    const run = ++generation.current;
    setError("");
    setPhase("starting");
    try {
      if (!(await requestRecordingPermissionsAsync()).granted) throw new Error("Allow microphone access for dictation.");
      if (run !== generation.current) return;
      await setAudioModeAsync({ allowsRecording: true });
      await recorder.prepareToRecordAsync();
      if (run !== generation.current) {
        const uri = recorder.uri;
        await recorder.stop().catch(() => {});
        erase(uri);
        await setAudioModeAsync({ allowsRecording: false });
        return;
      }
      recorder.record({ forDuration: 60 });
      recording.current = true;
      setPhase("recording");
      timer.current = setTimeout(() => void finish(), 59000);
    } catch (e) {
      if (run === generation.current) {
        erase(recorder.uri);
        discard();
        setError(String(e));
        void setAudioModeAsync({ allowsRecording: false }).catch(() => {});
      }
    }
  }
  async function finish() {
    if (!recording.current) return;
    const run = generation.current;
    recording.current = false;
    clearTimeout(timer.current);
    setPhase("stopping");
    try {
      await recorder.stop();
      if (run !== generation.current) {
        erase(recorder.uri);
        return;
      }
      if (!recorder.uri) throw new Error("No recording was saved.");
      file.current = recorder.uri;
      setPhase("review");
    } catch (e) {
      if (run === generation.current) {
        erase(recorder.uri);
        discard();
        setError(String(e));
      }
    } finally {
      void setAudioModeAsync({ allowsRecording: false }).catch(() => {});
    }
  }
  async function submit(destination: string) {
    if (!file.current || phase !== "review") return;
    const run = generation.current;
    setPhase("sending");
    try {
      const data = await new File(file.current).base64();
      if (run !== generation.current) return;
      const words = await call(destination, "voice.transcribe", { data, m4a: true, language });
      if (run === generation.current) insert(words);
    } catch (e) {
      if (run === generation.current) setError(String(e));
    } finally {
      if (run === generation.current) discard();
    }
  }
  return (
    <View style={{ flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: 12, paddingHorizontal: 6 }}>
      {phase === "idle" ? (
        <HeaderButton
          label="Dictate"
          onPress={() => {
            setError("");
            setPhase("options");
          }}
        />
      ) : phase === "options" ? (
        <>
          <Text style={{ color: c.sec }}>On device</Text>
          <HeaderButton label="Dansk" onPress={() => void onDevice("da-DK")} />
          <HeaderButton label="English" onPress={() => void onDevice("en-US")} />
          <HeaderButton label="Server…" onPress={() => void start()} />
          <HeaderButton label="Cancel" onPress={discard} />
        </>
      ) : phase === "local" ? (
        <>
          <HeaderButton label="Stop dictation" onPress={() => speech.stop()} />
          <HeaderButton label="Discard" onPress={discard} />
          <Text numberOfLines={2} style={{ color: c.sec }}>
            {partial || "Listening on device…"}
          </Text>
        </>
      ) : phase === "recording" ? (
        <>
          <HeaderButton label="Stop dictation" onPress={() => void finish()} />
          <HeaderButton label="Discard" onPress={discard} />
        </>
      ) : phase === "review" ? (
        <>
          <HeaderButton
            label={language === "da" ? "Dansk" : language === "en" ? "English" : "Auto language"}
            onPress={() => setLanguage(language === "auto" ? "da" : language === "da" ? "en" : "auto")}
          />
          <Text style={{ color: c.sec }}>Send audio for transcription</Text>
          <HeaderButton label={machine} onPress={() => void submit(machine)} />
          {hub && <HeaderButton label={hub} onPress={() => void submit(hub)} />}
          <HeaderButton label="Discard" onPress={discard} />
        </>
      ) : (
        <Text style={{ color: c.sec }}>{phase === "sending" ? "Transcribing…" : "Preparing audio…"}</Text>
      )}
      {!!error && <Text style={{ color: c.red }}>{error}</Text>}
    </View>
  );
}
