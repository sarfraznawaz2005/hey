import { forModel } from "./images";
import { paramFields } from "./params";
import type { Chat, Done, Message, ModelInfo, Stats } from "./types";

/** A user message split for display: attached files (CLI and desktop format) and the typed text. */
export function splitAttachments(content: string): { files: { name: string; image: boolean }[]; text: string } {
  const files: { name: string; image: boolean }[] = [];
  const text = content
    .replace(/^File (.+?):\n```\n[\s\S]*?\n```(?=\n\n|$)/gm, (_, name: string) => (files.push({ name, image: false }), ""))
    .replace(/!\[([^\]\n]*)\]\(hey-attachment:[\w.]+\)/g, (_, name: string) => (files.push({ name, image: true }), ""))
    .trim();
  return { files, text };
}

const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const pad = (n: number) => String(n).padStart(2, "0");

/** Start of every system message (PLAN 24): who the model is, and where the answer shows. Nothing in it changes from
 *  day to day, or the model would read it and the tool lists again. Like the CLI's `base_note`.
 *  `tools` = tools are in this request; the tools note then says what they can do. */
/** The "Short answers" button of a chat: one more sentence at the end of Hey's note. */
export const BRIEF = " Keep every answer short: give the answer first, in a few sentences, with no introduction and no closing remarks. Give more only when the user asks for detail or steps.";

export const baseNote = (tools = false, place = "", brief = false) =>
  "You are Hey, an assistant running offline on the user's Windows PC. Your name is Hey: when the user asks who or what you are, say that you are Hey." +
  (tools ? "" : " You have no internet access in this chat, so say so when asked for live information.") +
  " Your answer is shown with Markdown and math (LaTeX) support." +
  (place.trim() && ` The user is in ${place.trim()}. For news, weather and prices, use this place, also in the words of a web search (for example "news ${place.trim()}"). Do not mention it otherwise.`) +
  (brief ? BRIEF : "");

/** Models do not know the date. A question and its answer before the first message of each day tell it (PLAN 39), like
 *  `add_date` in the CLI. The day comes from the time the message was sent, so old messages never change and are not
 *  read again. */
const dateTurn = (d: Date) => [
  { role: "user", content: "What is the date today?" },
  { role: "assistant", content: `Today is ${DAYS[d.getDay()]}, ${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}.` },
];

/** The thought of the answer itself: `reasoning` starts with the thoughts of the tool steps (same rule in the CLI).
 *  The engine gives old thoughts only to a model that needs them (validate.rs `old_thoughts`). */
function lastThought(reasoning: string | null, steps: Record<string, unknown>[]): string {
  const before = steps.map((s) => s.reasoning_content ?? "").join("");
  const all = reasoning ?? "";
  return all.startsWith(before) ? all.slice(before.length) : all;
}

/** What the model did before its last text, in order. Older answers did not save it: their thought, then their steps. */
export function flowOf(m: Pick<Message, "reasoning" | "stats">): Done[] {
  const { flow, tools, thinking_s } = m.stats ?? {};
  if (flow || !tools?.length) return flow ?? [];
  return [...(m.reasoning ? [{ thought: m.reasoning.length, s: thinking_s ?? 0 }] : []), ...tools.map((tool) => ({ tool }))];
}
/** Where the last thought in `flow` ends in `reasoning`, and the seconds of all its thoughts. */
export function thoughtSoFar(flow: Done[]): { end: number; s: number } {
  const all = flow.filter((d) => "thought" in d);
  return { end: all.at(-1)?.thought ?? 0, s: all.reduce((n, d) => n + d.s, 0) };
}

export type ThinkLevel = "off" | "low" | "medium" | "high";
/** How long the model may think in this chat. null = it has no thinking mode. Only a model with a switch can be off. */
export const thinkLevel = (chat: Chat, kind: ModelInfo["capabilities"]["thinking"]): ThinkLevel | null =>
  kind === "none" ? null : kind === "toggle" && !chat.thinking ? "off" : (chat.params.reasoning_effort ?? "medium");

/** A new chat without an own choice takes the level from Settings (PLAN 81). Saved chats never change. */
export const withDefaultThink = (chat: Chat, level: ThinkLevel): Chat =>
  chat.id || chat.thinking !== null || level === "off" ? chat : { ...chat, thinking: true, params: { ...chat.params, reasoning_effort: level } };

/** OpenAI request body for this chat. `history` ends with the message to answer (or to continue).
 *  `steps` = the request has tools: the tool calls of earlier answers go in too. */
export function buildBody(chat: Chat, history: Message[], model: ModelInfo | undefined, loadAnyway = false, now = new Date(), tools = false, steps = tools, place = "", brief = false): Record<string, unknown> {
  const messages: Record<string, unknown>[] = [];
  messages.push({ role: "system", content: [baseNote(tools, place, brief), chat.system_prompt?.trim()].filter(Boolean).join("\n\n") });
  let day = "";
  for (const [i, m] of history.entries()) {
    if (m.role === "system" || (m.stats?.error && !m.content)) continue; // a failed answer: only its error is there
    const d = i === history.length - 1 || !m.created_at ? now : new Date(m.created_at);
    if (m.role === "user" && d.toDateString() !== day) {
      day = d.toDateString();
      messages.push(...dateTurn(d));
    }
    const old = (m.stats?.history ?? []) as Record<string, unknown>[];
    const thought = m.role === "assistant" && i < history.length - 1 ? lastThought(m.reasoning, old) : "";
    messages.push(...(steps ? old : []), { role: m.role, content: m.role === "assistant" ? forModel(m.content) : m.content, ...(thought && { reasoning_content: thought }) });
  }
  const body: Record<string, unknown> = { model: chat.model ?? model?.id, messages, ...paramFields(chat.params) };
  const kind = model?.capabilities.thinking;
  const think = kind && thinkLevel(chat, kind);
  if (think === "off") body.chat_template_kwargs = { enable_thinking: false };
  else if (think) body.reasoning_effort = think; // the engine turns it into a token limit (validate.rs)
  if (loadAnyway) body.hey_load_anyway = true;
  if (chat.params.read_all) body.hey_read_all = true;
  body.hey_gpu = chat.params.gpu ?? "ask"; // the engine asks only when the model does not fit on the card
  return body;
}

/** Start of the engine's note when the model got only parts of a long file (quick.rs). */
export const QUICK_READ = "Quick read:";

/** The stats line values, taken from llama-server `timings` and `usage` (PLAN 8.3). */
export function statsFrom(timings: Record<string, number> | null, usage: Record<string, number> | null, thinkingMs: number | null, finish: string | null): Stats {
  const s: Stats = {};
  if (timings) {
    s.tps = timings.predicted_per_second;
    s.tokens = timings.predicted_n;
    s.seconds = ((timings.prompt_ms ?? 0) + (timings.predicted_ms ?? 0)) / 1000;
    s.prompt_tps = timings.prompt_per_second;
    s.prompt_tokens = timings.prompt_n;
  }
  if (usage?.total_tokens) s.ctx_used = usage.total_tokens;
  if (thinkingMs != null) s.thinking_s = thinkingMs / 1000;
  if (finish) s.finish = finish;
  return s;
}

export function statsLine(s: Stats | null): string {
  if (!s || s.tps == null) return "";
  const parts = [`Wrote ${s.tokens} tokens (${s.tps.toFixed(1)}/s)`];
  if (s.prompt_tps) parts.push(`read ${s.prompt_tokens ?? "?"} (${s.prompt_tps.toFixed(1)}/s)`);
  return [...parts, `${(s.seconds ?? 0).toFixed(1)} s in total`].join(" · ");
}

export const STATS_HELP = "A token is a piece of a word. Wrote = the answer. Read = the new part of your message and the chat that the model read first. /s = tokens per second.";

/** Chat title from the first words of the first message (PLAN 8.3). */
export function titleFrom(content: string): string {
  // The typed text, not an attached file's text; only files: their names.
  const { files, text: typed } = splitAttachments(content);
  const text = typed || files.map((f) => f.name).join(", ");
  const words = text.replace(/\s+/g, " ").trim().split(" ").slice(0, 8).join(" ");
  return (words.length > 60 ? words.slice(0, 57) + "..." : words) || "New chat";
}

export function dayGroup(ms: number, now = Date.now()): "Today" | "Yesterday" | "Earlier" {
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  if (ms >= start.getTime()) return "Today";
  if (ms >= start.getTime() - 86_400_000) return "Yesterday";
  return "Earlier";
}

/** A read this long gets an info bubble. */
const SLOW_MS = 15_000;
/** Fewer tokens than this say nothing about the speed. */
const MIN_STEP = 32;
/** `show` = slow enough for the bubble. `end` null = the speed is not known yet. `first` = the first report of this read. */
export type SlowRead = { tokens: number; show: boolean; end: number | null; perToken: number | null; first: { processed: number; time_ms: number } | null; time_ms: number };

/** How long the model still reads, from its own speed in this read: so it fits any model and any PC. Undefined = nothing known yet.
 *  The first report is no speed: Windows may still load the model file in that time, and the first step can be a small one
 *  (measured: 82 tokens in 28 s, "24 minutes" for a read of 37 s). So the speed comes from what is read after it. */
export function slowRead(p: { total: number; cache: number; processed: number; time_ms: number }, before: SlowRead | undefined, now = Date.now()): SlowRead | undefined {
  const done = p.processed - p.cache;
  if (done <= 0) return before;
  const tokens = p.total - p.cache;
  const first = before?.first && p.time_ms >= before.time_ms ? before.first : null; // less time = the next read started
  const more = first ? p.processed - first.processed : 0;
  const perToken = more >= MIN_STEP ? (p.time_ms - first!.time_ms) / more : before?.perToken ?? null;
  return {
    tokens: Math.max(tokens, before?.show ? before.tokens : 0),
    show: !!before?.show || (p.time_ms >= 1000 && tokens * (perToken ?? p.time_ms / done) > SLOW_MS),
    end: perToken == null ? null : now + (p.total - p.processed) * perToken,
    perToken, first: first ?? { processed: p.processed, time_ms: p.time_ms }, time_ms: p.time_ms,
  };
}

export function timeLeft(ms: number | null): string {
  if (ms == null) return "Working out the time left…";
  if (ms < 8000) return "Almost done.";
  if (ms < 55_000) return `About ${Math.ceil(ms / 10_000) * 10} seconds left.`;
  const min = Math.max(1, Math.round(ms / 60_000));
  return `About ${min} minute${min === 1 ? "" : "s"} left.`;
}

/** A time for people: "850 ms", "6.4 s", "2 min 5 s". */
export const took = (ms: number) => ms < 1000 ? `${Math.round(ms)} ms` : ms < 60_000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.floor(ms / 60_000)} min ${Math.floor(ms % 60_000 / 1000)} s`;
/** A tool step with its time at the end ("web_search rain · 1.2 s"), as [step, time]. Old chats have no time. */
export const stepTime = (step: string): [string, string] => { const m = / · (\d[\d.]* (?:ms|s|min \d+ s))$/.exec(step); return m ? [step.slice(0, m.index), m[1]] : [step, ""]; };
