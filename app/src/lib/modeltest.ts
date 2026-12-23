// The model test on the Models page (PLAN 40): 8 short tasks with an answer that code can check.
import { chatStream, engineStatus, tools } from "./api";
import { baseNote } from "./chat";
import { addCallDelta, type ToolCall } from "./tools";
import type { ModelInfo } from "./types";

export type StepResult = { ok: boolean | null; /** Wrong at first, right with thinking on. */ thinking?: boolean; answer: string; /** Why it failed, or why it did not run (ok null). */ note?: string };
export type TestResult = { when: number; size: number; steps: StepResult[]; tps: number | null; read: number | null; ram: number | null };

type Turn = { role: "user" | "assistant"; content: string };
type Reply = { text: string; calls: ToolCall[] };
type Step = {
  name: string;
  ask: Turn[];
  /** Tokens for the answer, without thinking. */
  max: number;
  /** null = right, else what is wrong. */
  check: (r: Reply) => string | null;
  tool?: boolean;
  /** The model's own sampler values, like in a chat. The other steps use temperature 0: the same answer each time. */
  free?: boolean;
};

const ask = (content: string): Turn[] => [{ role: "user", content }];
const words = (t: string): string[] => t.toLowerCase().match(/\p{L}+/gu) ?? [];

/** Text a chat must never show: template parts, or characters that broke. */
const broken = (t: string) => /<\|?\/?(im_|end_|start_|tool_call|assistant|user|s>)|\[\/?INST\]|\uFFFD/.test(t);

/** The same words again and again: under half of the groups of 4 words are different. */
export function loops(t: string): boolean {
  const w = words(t);
  if (w.length < 24) return false;
  const groups = w.slice(3).map((_, i) => w.slice(i, i + 4).join(" "));
  return new Set(groups).size < groups.length / 2;
}

const NOTICE =
  "Green Street Library. Our opening hours changed this month. On Monday and Tuesday we open at 9 am and close at 5 pm. " +
  "On Wednesday we are closed all day, because the staff sort the new books. On Thursday we open at 11 am and close at 8 pm, " +
  "so people can come after work. On Friday we open at 9 am and close at 4 pm. The children's room on the second floor closes one hour earlier each day. " +
  "You can keep a book for 21 days. A late book costs 10 cents a day. The coffee machine is next to the stairs.";

export const STEPS: Step[] = [
  { name: "Loads and answers", ask: ask("Say hello in one short sentence."), max: 60, check: (r) => (words(r.text).length ? null : "There was no answer.") },
  {
    name: "Follows a simple order",
    ask: ask("What color is a clear sky during the day? Answer with one word only."),
    max: 60,
    check: (r) => (words(r.text).join() === "blue" ? null : 'The right answer is only the word "Blue".'),
  },
  {
    // Not "answer with the number only": without thinking a model works the sum out in its answer, else it guesses.
    name: "Easy math",
    ask: ask("I buy 14 pens. Each pen costs 3 dollars. I pay with a 50 dollar bill. How many dollars do I get back? Work it out, then write the answer on the last line."),
    max: 300,
    check: (r) => {
      const n = (r.text.match(/\d+(\.\d+)?/g) ?? []).map(Number); // the answer comes before or after the working
      return n[0] === 8 || n.at(-1) === 8 ? null : "The right answer is 8.";
    },
  },
  {
    name: "Easy logic",
    ask: ask("Tom is taller than Anna. Anna is taller than Ben. Who is the shortest?"),
    max: 300,
    check: (r) => {
      const names = words(r.text).filter((w) => ["tom", "anna", "ben"].includes(w));
      return names[0] === "ben" || names.at(-1) === "ben" ? null : "The right answer is Ben.";
    },
  },
  {
    name: "Remembers the chat",
    ask: [
      ...ask("Hi, my name is Lena. I have a cat. Her name is Pixel."),
      { role: "assistant", content: "Nice to meet you, Lena!" },
      ...ask("What is the capital of Italy?"),
      { role: "assistant", content: "The capital of Italy is Rome." },
      ...ask("What is the name of my cat?"),
    ],
    max: 100,
    check: (r) => (words(r.text).includes("pixel") ? null : "The right answer is Pixel."),
  },
  {
    name: "Finds a fact in a text",
    ask: ask(`${NOTICE}\n\nOn which day does the library close at 8 pm? Answer with the day only.`),
    max: 100,
    check: (r) => {
      const days = words(r.text).filter((w) => /^(mon|tues|wednes|thurs|fri|satur|sun)day$/.test(w));
      return days.length && days.every((d) => d === "thursday") ? null : "The right answer is Thursday.";
    },
  },
  {
    name: "Uses a tool",
    ask: ask("Search the web for the newest version of Python."),
    max: 200,
    tool: true,
    check: (r) => {
      const c = r.calls.find((x) => x.name === "web_search");
      if (!c) return "It did not call the web search tool.";
      try {
        return /python/i.test(String(JSON.parse(c.args).query)) ? null : "It searched for something else.";
      } catch {
        return "It called the tool in a wrong way.";
      }
    },
  },
  {
    name: "Writes clean text",
    ask: ask("Write a story about a fox and a river. Use about 120 words."),
    max: 400,
    free: true,
    check: (r) => (broken(r.text) ? "The text has broken parts." : loops(r.text) ? "It repeats itself." : words(r.text).length < 40 ? "The story is much too short." : null),
  },
];

/** The question of a step, for the result list. */
export const question = (s: Step) => s.ask.at(-1)!.content;

export const passed = (r: TestResult) => r.steps.filter((s) => s.ok).length;
export const counted = (r: TestResult) => r.steps.filter((s) => s.ok !== null).length;
export function verdict(r: TestResult): "Good" | "Some weak points" | "Weak" {
  const failed = counted(r) - passed(r);
  return failed === 0 ? "Good" : failed <= 2 ? "Some weak points" : "Weak";
}

const THINK = 1500; // more tokens for models that always think

/**
 * Runs the steps one after the other. `onStep` gets each result, `onNotice` what the engine does now ("loading model…").
 * Throws when the engine or the model cannot run, or when the user stops it.
 */
export async function runTest(m: ModelInfo, signal: AbortSignal, onStep: (i: number, r: StepResult) => void, onNotice: (text: string | null) => void): Promise<TestResult> {
  const steps: StepResult[] = [];
  let tps: number | null = null;
  let read = null as { n: number; tps: number } | null;
  const thinks = m.capabilities.thinking;
  /** One question. `think` = thinking on, for a model with a switch. */
  const tryStep = async (s: Step, think: boolean): Promise<StepResult> => {
    const again = think ? `${s.name}: again with thinking on` : null;
    onNotice(again);
    const t = s.tool ? await tools.info() : null;
    const body = {
      model: m.id,
      messages: [{ role: "system", content: t ? `${baseNote(true)}\n\n${t.web_note}` : baseNote() }, ...s.ask],
      max_tokens: s.max + (think || thinks === "always" || thinks === "effort" ? THINK : 0),
      ...(!s.free && { temperature: 0 }),
      ...(thinks === "toggle" && !think && { chat_template_kwargs: { enable_thinking: false } }),
      ...(think && { reasoning_effort: "medium" }),
      ...((thinks === "effort" || thinks === "always") && { reasoning_effort: "low" }),
      ...(t && { tools: t.web_schemas }),
    };
    const calls: ToolCall[] = [];
    let text = "";
    let cut = false;
    for await (const ev of chatStream(body, signal)) {
      if (ev.type === "notice") onNotice(ev.text === "reading your message" ? again : ev.text);
      if (ev.type === "content") text += ev.text;
      if (ev.type === "tool_call") addCallDelta(calls, ev);
      if (ev.type === "finish") cut = ev.reason === "length";
      if (ev.type === "timings") {
        const x = ev.timings;
        if (s.free && !think) tps = x.predicted_per_second ?? null;
        if (x.prompt_n > (read?.n ?? 0)) read = { n: x.prompt_n, tps: x.prompt_per_second };
      }
    }
    onNotice(null);
    text = text.trim();
    const wrong = s.check({ text, calls });
    const answer = [text, ...calls.map((c) => `${c.name} ${c.args}`)].filter(Boolean).join("\n");
    return { ok: !wrong, answer, ...(wrong && { note: cut && !text ? "It was still thinking when its time was over." : wrong }) };
  };
  for (const [i, s] of STEPS.entries()) {
    if (s.tool && !m.capabilities.tools) steps.push({ ok: null, answer: "", note: "This model has no tools." });
    else {
      let r = await tryStep(s, false);
      if (!r.ok && thinks === "toggle") {
        const b = await tryStep(s, true);
        // Still a miss: a new chat has thinking off. But the user learns what to switch on.
        r = b.ok ? { ok: false, thinking: true, answer: b.answer, note: "Works only with thinking on." } : { ...r, note: `${r.note} Thinking did not help.` };
      }
      steps.push(r);
    }
    onStep(i, steps[i]);
  }
  const ram = await engineStatus().then((s) => s.ram.models_bytes, () => null);
  return { when: Date.now(), size: m.size_bytes, steps, tps, read: read?.tps ?? null, ram };
}

const KEY = "hey.modelTest";
const all = (): Record<string, TestResult> => {
  try { return JSON.parse(localStorage.getItem(KEY) ?? "{}"); } catch { return {}; }
};
/** The last full test of this file. Another file with the same name, or another set of steps, has no result. */
export function savedTest(m: ModelInfo): TestResult | null {
  const r = all()[m.id];
  return r && r.size === m.size_bytes && r.steps.length === STEPS.length ? r : null;
}
export const saveTest = (id: string, r: TestResult) => localStorage.setItem(KEY, JSON.stringify({ ...all(), [id]: r }));
