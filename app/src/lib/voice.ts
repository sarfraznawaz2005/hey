// Voice input (PLAN 16): the pure parts. Composer.tsx runs the mic button.

/** Puts spoken text at the cursor (or over the selection), with a space on each side where needed. */
export function insertAt(value: string, start: number, end: number, text: string): { value: string; caret: number } {
  const t = text.trim();
  if (!t) return { value, caret: end };
  const before = value.slice(0, start);
  const after = value.slice(end);
  const pre = before && !/\s$/.test(before) ? " " : "";
  const post = after && !/^[\s.,!?;:]/.test(after) ? " " : "";
  const out = before + pre + t + post;
  return { value: out + after, caret: out.length };
}

/** 7.4 -> "0:07". */
export const clock = (secs: number) => `${Math.floor(secs / 60)}:${String(Math.floor(secs % 60)).padStart(2, "0")}`;

/** The whisper models Hey offers (official ggerganov/whisper.cpp repo). Sizes come live from Hugging Face. */
export const VOICE_MODELS = [
  { file: "ggml-base.en.bin", name: "base.en", note: "Recommended. About 3 s for 10 s of speech." },
  { file: "ggml-tiny.en.bin", name: "tiny.en", note: "Faster (about 2 s), a bit less exact." },
];
export const VOICE_REPO = "ggerganov/whisper.cpp";
