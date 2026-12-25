import type { ParamKey, Params } from "./types";

// Same ranges as the engine (crates/hey/src/engine/validate.rs RANGES).
export const PARAMS: { key: ParamKey; label: string; min: number; max: number; step: number; whole: boolean; hint: string }[] = [
  { key: "temperature", label: "Temperature", min: 0, max: 2, step: 0.05, whole: false, hint: "Higher is more random." },
  { key: "top_p", label: "Top P", min: 0, max: 1, step: 0.01, whole: false, hint: "Keep the likeliest tokens up to this total chance." },
  { key: "top_k", label: "Top K", min: 0, max: 200, step: 1, whole: true, hint: "Keep only this many likeliest tokens. 0 = off." },
  { key: "min_p", label: "Min P", min: 0, max: 1, step: 0.01, whole: false, hint: "Drop tokens much less likely than the best one." },
  { key: "repeat_penalty", label: "Repeat penalty", min: 1, max: 2, step: 0.01, whole: false, hint: "Higher repeats less." },
  { key: "presence_penalty", label: "Presence penalty", min: -2, max: 2, step: 0.1, whole: false, hint: "Higher brings new topics." },
  { key: "frequency_penalty", label: "Frequency penalty", min: -2, max: 2, step: 0.1, whole: false, hint: "Higher repeats words less." },
  { key: "max_tokens", label: "Max answer tokens", min: 1, max: 131072, step: 1, whole: true, hint: "Stop the answer after this many tokens." },
];

/** The ones that a model, and all models together, can have a value for (hey-core settings.rs PARAMS). */
export const SAMPLERS = PARAMS.slice(0, 5);

/** Error text for a typed value, or null when it is valid. Empty text means "use the default". */
export function checkParam(key: ParamKey, text: string): string | null {
  const p = PARAMS.find((x) => x.key === key)!;
  if (text.trim() === "") return null;
  const n = Number(text);
  if (!Number.isFinite(n)) return "Type a number.";
  if (p.whole && !Number.isInteger(n)) return "Type a whole number.";
  if (n < p.min || n > p.max) return `Use ${p.min} to ${p.max}.`;
  return null;
}

/** Request fields from the chat's own values. Unset values use the model and engine defaults. */
export function paramFields(params: Params): Record<string, number | string> {
  const out: Record<string, number | string> = {};
  for (const p of PARAMS) {
    const v = params[p.key];
    if (typeof v === "number" && checkParam(p.key, String(v)) === null) out[p.key] = v;
  }
  return out;
}
