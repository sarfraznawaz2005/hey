// Read aloud with the voices of Windows. Voices that send the text to a server are never used.
import { plainText } from "./exporters";

export const canSpeak = typeof window !== "undefined" && "speechSynthesis" in window;

/** What is read: no code, no pictures, no table lines. "" = nothing to read. */
export const speakable = (md: string) =>
  plainText(md.replace(/```[\s\S]*?(```|$)/g, "\n").replace(/!\[[^\]]*\]\([^)]*\)/g, ""))
    .replace(/^[\s|:-]+$/gm, "")
    .replace(/[|•]/g, " ")
    .replace(/\s*\n\s*/g, "\n")
    .trim();

/** The Windows voice for this text: the default one, else one in the user's language. */
export function pickVoice(voices: SpeechSynthesisVoice[], lang = navigator.language): SpeechSynthesisVoice | undefined {
  const own = voices.filter((v) => v.localService);
  return own.find((v) => v.default) ?? own.find((v) => v.lang.slice(0, 2) === lang.slice(0, 2)) ?? own[0];
}

/** The browser fills the list a moment after the first question. */
async function voices(): Promise<SpeechSynthesisVoice[]> {
  const s = window.speechSynthesis;
  if (!s.getVoices().length) await new Promise((r) => { s.addEventListener("voiceschanged", r, { once: true }); setTimeout(r, 1500); });
  return s.getVoices();
}

let now: { said?: SpeechSynthesisUtterance; end: (err?: string) => void } | null = null;

export function stopReading() {
  const was = now;
  now = null;
  if (canSpeak) window.speechSynthesis.cancel();
  was?.end();
}

/** `end` is called once: at the end of the text, after Stop, or with the reason why it cannot read. */
export async function readAloud(md: string, end: (err?: string) => void) {
  stopReading();
  const mine: typeof now = { end };
  now = mine;
  const voice = pickVoice(await voices());
  if (now !== mine) return; // stopped while it waited
  const done = (err?: string) => { if (now === mine) { now = null; end(err); } };
  if (!voice) return done("Windows has no voice on this PC. Add one in Windows Settings > Time & language > Speech.");
  const u = new SpeechSynthesisUtterance(speakable(md).slice(0, 32000)); // the longest text it takes
  u.voice = voice;
  u.lang = voice.lang;
  u.onend = () => done();
  u.onerror = () => done("Windows could not read this text.");
  mine.said = u; // without this the browser can forget it before the end
  window.speechSynthesis.speak(u);
}
