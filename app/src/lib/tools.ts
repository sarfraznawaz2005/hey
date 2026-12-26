// The desktop tool loop's pure parts (PLAN 22). App.tsx runs the loop.

export type ToolCall = { id: string; name: string; args: string };

/** Streamed tool calls come in pieces keyed by index: the first has id and name, then argument text. */
export function addCallDelta(calls: ToolCall[], d: { index: number; id?: string; name?: string; args?: string }) {
  const c = (calls[d.index] ??= { id: "", name: "", args: "" });
  if (d.id) c.id = d.id;
  if (d.name) c.name += d.name;
  if (d.args) c.args += d.args;
}

/** The assistant message that asked for the calls, in OpenAI form. */
export const callMessage = (content: string, calls: ToolCall[], thought = "") => ({
  role: "assistant",
  content,
  ...(thought && { reasoning_content: thought }),
  tool_calls: calls.map((c, i) => ({ id: c.id || `call_${i}`, type: "function", function: { name: c.name, arguments: c.args || "{}" } })),
});

const KEEP = 6500; // characters: a whole web page (`PAGE` in web.rs) fits; the same number is in the CLI

/** The tool steps of one answer, kept in its stats (same format as `short_steps` in the CLI). The model must see
 *  its earlier calls: without them small models copy "done" and call no tool. Long texts are cut.
 *  A cut costs time: the model must read all that follows it again (13 s after one web search), so most results stay whole. */
export function shortSteps(msgs: Record<string, unknown>[]): Record<string, unknown>[] {
  // A stopped answer can end inside a round: a call without its result is not valid history.
  const last = msgs.findLastIndex((m) => m.tool_calls);
  const whole = last < 0 || msgs.slice(last).filter((m) => m.role === "tool").length === (msgs[last].tool_calls as unknown[]).length;
  return (whole ? msgs : msgs.slice(0, last)).map((m) => {
    if (m.role === "tool") {
      const t = [...String(m.content)];
      return t.length > KEEP ? { ...m, content: `${t.slice(0, KEEP).join("")}… (cut)` } : m;
    }
    const calls = m.tool_calls as { function: { arguments: string } }[] | undefined;
    if (!calls) return m; // Hey's own words after a search (ANSWER_NOW, DEEPER)
    return { ...m, tool_calls: calls.map((c) => (c.function.arguments.length > 2000 ? { ...c, function: { ...c.function, arguments: "{}" } } : c)) };
  });
}

/** Safety net (PLAN 69): a small model sometimes starts with "I don't have web search" while web_search is offered, and
 *  no rule text stops it (Ling: 1 to 3 of 18 answers). Hey then searches itself. null = too early to say.
 *  Same rule and words as `web_denied` in the CLI's tools.rs.
 *  shortcut: English only, other languages pass; add their words when a user reports one. */
const NET_CUES = ["i don't", "i do not", "i can't", "i cannot", "i can not", "i'm unable", "i am unable", "i'm not able", "i am not able", "i'm not connected", "i am not connected", "i lack", "i have no", "i currently don't", "i currently do not", "i currently can't", "i currently cannot", "i currently have no"];
/** A word after the cue, in the same sentence, starts with one of these. */
const NET_WORDS = ["web", "internet", "online", "search", "brows", "real-time", "realtime", "latest", "recent", "up-to-date"];
/** "I don't have any information about ...": a search can get it. Not "enough information" (a maths question) or facts about the user. */
const NET_FACTS = /^(information|info|knowledge|data)$/, NET_NOT = /^(enough|sufficient|personal|you|your|yourself|previous|private)$/;
export function webDenied(text: string, done = false): boolean | null {
  const t = text.trimStart().replace(/\u2019/g, "'").toLowerCase();
  // The first sentence; a short start like "Sure!" does not end it.
  const cut = t.slice(25).search(/[.!?\n]/);
  const early = cut < 0 && !done && t.length < 200;
  // Too early: the last word may still grow ("live" to "lives").
  const head = early ? t.slice(0, t.lastIndexOf(" ") + 1) : cut < 0 ? t.slice(0, 200) : t.slice(0, 25 + cut);
  const hit = NET_CUES.some((cue) => {
    for (let i = head.indexOf(cue); i >= 0; i = head.indexOf(cue, i + 1)) {
      const rest = head.slice(i + cue.length, i + cue.length + 80).split(/[.!?\n]/)[0];
      if (/[a-z0-9]$/.test(head.slice(0, i)) || /^[a-z0-9]/.test(rest)) continue;
      const words = rest.split(/[^a-z0-9-]+/);
      if (rest.includes("look up") || words.some((w) => w === "live" || NET_WORDS.some((p) => w.startsWith(p)))) return true;
      if ((/ (no|lack)$/.test(cue) || /^ (currently )?have /.test(rest)) && words.some((w) => NET_FACTS.test(w)) && !words.some((w) => NET_NOT.test(w))) return true;
    }
    return false;
  });
  return hit || (early ? null : false);
}

const OFFERS = ["would you like me to", "do you want me to", "want me to", "you'd like me to", "you would like me to", "shall i", "should i", "if you'd like, i can", "if you want, i can", "if you like, i can"];
/** Not an offer for this question: "search for something", "search your files". */
const OFFER_NOT = /^(something|anything|your|files?|folders?|documents?|computer|pc|code)$/;
/** A short answer that ends with "Would you like me to search?". Web search needs no permission, so Hey does it at once.
 *  A long answer that offers more stays: it has the answer already. Same rule and words as `offers_search` in the CLI's tools.rs. */
export function offersSearch(text: string): boolean {
  const t = text.trim().replace(/\u2019/g, "'").toLowerCase();
  if (t.length > 600) return false;
  const tail = t.slice(-250);
  return OFFERS.some((cue) => {
    const i = tail.lastIndexOf(cue);
    if (i < 0 || /[a-z0-9]$/.test(tail.slice(0, i))) return false;
    const words = tail.slice(i + cue.length).split(/[.!?\n]/)[0].split(/[^a-z0-9]+/);
    const look = words.includes("look") && (words.includes("up") || words.includes("online"));
    return (look || words.some((w) => w.startsWith("search") || w.startsWith("brows"))) && !words.some((w) => OFFER_NOT.test(w));
  });
}

/** These words mean the question before this one; so does a question of 1 or 2 words. */
const FOLLOW = /(^and |^what about |^how about |\b(he|she|it|they|him|her|them|his|its|their|this|that|these|those|same|more|else)\b)/i;

/** What Hey searches for then: only words the user typed, never the text of a file. `before` = the question before
 *  this one: a short follow-up ("and his wife?") means nothing alone. "": no usable words, so no search. */
export function netQuery(before: string, typed: string): string {
  const clean = (s: string) => s.replace(/\s+/g, " ").trim();
  [before, typed] = [clean(before), clean(typed)];
  if (!typed || [...typed].length > 300) return "";
  return [...(typed.length < 40 && (FOLLOW.test(typed) || typed.split(" ").length < 3) && before && before.length <= 160 ? `${before} ${typed}` : typed)].slice(0, 200).join("");
}

/** Quick web answer (PLAN 77). The model must answer after one search; a page costs a small PC a minute or more. Ling
 *  opened pages anyway when this stood in the search result, and with `tool_choice: "none"` it wrote the call as text.
 *  The first message is there because some templates want user and assistant in turns. They are saved with the steps.
 *  fit.rs knows the start of both user texts: change them there too. */
export const ANSWER_NOW = [
  { role: "assistant", content: "I have the search results." },
  { role: "user", content: "Answer my question now from these results: a short answer with the main facts, in the language of my question. Do not open pages. Name the sources." },
];
/** "Look deeper": comes after the quick answer, so the model reads only this and the new pages. */
export const DEEPER = { role: "user" as const, content: "Look deeper now: open the best two pages from the results with web_fetch (if one does not open, open another), then answer my question again, more fully, in the language of my question. Name the sources." };
/** The start of a search result that has results (`list` in web.rs). */
export const FOUND = "Web results for ";

export const MAX_STEPS = 20;

/** Same rule and words as `is_failure` and `AGAIN` in the CLI's tools.rs. */
export const isFailure = (text: string) => /^(Error|exit code (?!0\b))/.test(text);
export const AGAIN = "Error: you ran exactly this just now and it failed, so it was not run again. Do it in a different way, or tell the user what you know.";
