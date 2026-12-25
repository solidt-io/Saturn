import { Platform } from "react-native";
import * as SecureStore from "expo-secure-store";
import * as Speech from "expo-speech";
import { ExpoSpeechRecognitionModule as recognizer } from "expo-speech-recognition";
import type { Ears, Mouth } from "./voice.ts";

export interface VoiceSettings {
  lang: string;
  /** Whether the phone's speech service may send audio over the network. */
  online: boolean;
}

export async function loadVoiceSettings(): Promise<VoiceSettings> {
  const saved: Partial<VoiceSettings> = JSON.parse((await SecureStore.getItemAsync("saturn.voice")) ?? "{}");
  return { lang: saved.lang ?? Intl.DateTimeFormat().resolvedOptions().locale, online: saved.online ?? false };
}

export function saveVoiceSettings(s: VoiceSettings): Promise<void> {
  return SecureStore.setItemAsync("saturn.voice", JSON.stringify(s));
}

export const base = (tag: string): string => tag.split(/[-_]/)[0].toLowerCase();
const same = (a: string, b: string): boolean => a.replace("_", "-").toLowerCase() === b.replace("_", "-").toLowerCase();

export interface Languages {
  /** Languages the phone can listen to, or can at least speak when its recognizer does not say. */
  all: string[];
  /** Those it recognizes without a network. */
  installed: string[];
  voices: Speech.Voice[];
}

export async function loadLanguages(): Promise<Languages> {
  const [heard, voices] = await Promise.all([
    recognizer.getSupportedLocales({}).catch(() => ({ locales: [], installedLocales: [] })),
    Speech.getAvailableVoicesAsync().catch(() => []),
  ]);
  const all = new Set([...heard.locales, ...heard.installedLocales, ...voices.map((v) => v.language)].map((l) => l.replace("_", "-")));
  return { all: [...all].sort(), installed: heard.installedLocales, voices };
}

export const recognizesOffline = (l: Languages, lang: string): boolean => l.installed.some((x) => same(x, lang));
export const speaks = (l: Languages, lang: string): boolean => l.voices.some((v) => base(v.language) === base(lang));
export const canDownload = Platform.OS === "android" && Number(Platform.Version) >= 33;

export async function downloadLanguage(locale: string): Promise<boolean> {
  return (await recognizer.androidTriggerOfflineModelDownload({ locale })).status === "download_success";
}

const nothingSaid = new Set(["no-speech", "speech-timeout", "busy"]);

export function phoneEars(online: () => boolean): Ears & { close(): void } {
  let on: Parameters<Ears["listen"]>[1] | null = null;
  /** The recognizer reports an end after each session, and a new one may only start after that. */
  let open = false;
  let next: (() => void) | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const finish = (tell: (to: NonNullable<typeof on>) => void) => {
    const to = on;
    on = null;
    if (to) tell(to);
  };
  const ended = () => {
    clearTimeout(timer);
    open = false;
    const start = next;
    next = null;
    if (start) start();
    else finish((to) => to.silence());
  };
  const subs = [
    recognizer.addListener("result", (e) => {
      const text = e.results[0]?.transcript ?? "";
      if (next) return;
      if (e.isFinal) finish((to) => to.final(text));
      else on?.partial(text);
    }),
    recognizer.addListener("error", (e) => {
      if (next || e.error === "aborted") return;
      finish((to) => (nothingSaid.has(e.error) ? to.silence() : to.error(e.message || e.error)));
    }),
    recognizer.addListener("end", ended),
  ];
  return {
    listen(lang, handlers) {
      const start = () => {
        on = handlers;
        open = true;
        try {
          recognizer.start({
            lang,
            interimResults: true,
            continuous: false,
            addsPunctuation: true,
            androidAudioFocus: true,
            requiresOnDeviceRecognition: !online(),
            androidIntentOptions: { EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS: 2000 },
          });
        } catch (e) {
          open = false;
          finish((to) => to.error(String(e)));
        }
      };
      if (!open) return start();
      next = start;
      clearTimeout(timer);
      timer = setTimeout(ended, 1500);
    },
    stop() {
      on = null;
      next = null;
      clearTimeout(timer);
      if (open) recognizer.abort();
    },
    close() {
      this.stop();
      for (const s of subs) s.remove();
    },
  };
}

export function phoneMouth(voices: () => Speech.Voice[]): Mouth {
  return {
    say(text, lang, done) {
      let over = false;
      const end = () => {
        if (!over) done();
        over = true;
      };
      Speech.speak(text, {
        // Android takes a bare language here and falls back to the phone's own for a full tag.
        language: Platform.OS === "android" ? base(lang) : lang,
        voice: voices().find((v) => same(v.language, lang))?.identifier,
        onDone: end,
        onStopped: end,
        onError: end,
      });
    },
    stop: () => void Speech.stop(),
  };
}

const names: Record<string, string> = {
  af: "Afrikaans", ar: "العربية", bg: "Български", bn: "বাংলা", ca: "Català", cmn: "中文", cs: "Čeština", cy: "Cymraeg", da: "Dansk",
  de: "Deutsch", el: "Ελληνικά", en: "English", es: "Español", et: "Eesti", eu: "Euskara", fa: "فارسی", fi: "Suomi", fil: "Filipino",
  fr: "Français", gl: "Galego", gu: "ગુજરાતી", he: "עברית", hi: "हिन्दी", hr: "Hrvatski", hu: "Magyar", hy: "Հայերեն", id: "Indonesia",
  is: "Íslenska", it: "Italiano", ja: "日本語", kn: "ಕನ್ನಡ", ko: "한국어", lt: "Lietuvių", lv: "Latviešu", ml: "മലയാളം", mr: "मराठी",
  ms: "Melayu", nb: "Norsk", nl: "Nederlands", no: "Norsk", pl: "Polski", pt: "Português", ro: "Română", ru: "Русский", sk: "Slovenčina",
  sl: "Slovenščina", sr: "Српски", sv: "Svenska", sw: "Kiswahili", ta: "தமிழ்", te: "తెలుగు", th: "ไทย", tr: "Türkçe", uk: "Українська",
  ur: "اردو", vi: "Tiếng Việt", yue: "粵語", zh: "中文",
};

export function languageName(tag: string): string {
  const name = names[base(tag)];
  return name ? `${name} (${tag})` : tag;
}
