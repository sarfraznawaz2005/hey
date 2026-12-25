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
  const whole = last < 0 || msgs.length - 1 - last === (msgs[last].tool_calls as unknown[]).length;
  return (whole ? msgs : msgs.slice(0, last)).map((m) => {
    if (m.role === "tool") {
      const t = [...String(m.content)];
      return t.length > KEEP ? { ...m, content: `${t.slice(0, KEEP).join("")}… (cut)` } : m;
    }
    const calls = m.tool_calls as { function: { arguments: string } }[];
    return { ...m, tool_calls: calls.map((c) => (c.function.arguments.length > 2000 ? { ...c, function: { ...c.function, arguments: "{}" } } : c)) };
  });
}

export const MAX_STEPS = 20;

/** Same rule and words as `is_failure` and `AGAIN` in the CLI's tools.rs. */
export const isFailure = (text: string) => /^(Error|exit code (?!0\b))/.test(text);
export const AGAIN = "Error: you ran exactly this just now and it failed, so it was not run again. Do it in a different way, or tell the user what you know.";
