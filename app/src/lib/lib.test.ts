import { callMessage, netQuery, offersSearch, shortSteps, webDenied } from "./tools";
import { describe, expect, it } from "vitest";
import { SseParser } from "./sse";
import { STEPS, counted, looksLikeRefusal, verdict } from "./modeltest";
import { checkParam, paramFields } from "./params";
import { buildBody, dayGroup, slowRead, splitAttachments, timeLeft, statsFrom, statsLine, titleFrom, took, stepTime } from "./chat";
import { bestFile, groupFiles, quantHint, saneTotal, slowDense } from "./hf";

describe("safety net for 'I cannot search'", () => {
  it("sees it in many words, and leaves normal answers alone", () => {
    // The same lines as in the CLI's tools.rs. All from Ling Tiny, 2026-12-26.
    for (const said of [
      "I don't have a current web search tool available, but I can share what I know about Imran Khan.",
      "I don't have a tool to look up general information. However, I can share what I know",
      "I don't have the web search capability to look up recent information about Elon Musk.",
      "I don't have web search capability, so I can't look up current information.",
      "I don't have access to real-time information, but here's what I know about Elon Musk:\n\nElon",
      "I don't have a specific web search tool available, so I can't provide real-time",
      "I don't have real-time internet access, so I can't provide the most current information",
      "I don't have real-time data, but I can tell you based on general knowledge: Elon Musk is",
      "I don't have internet access, so I can't search for the most up-to-date information.",
      "I don't have access to live search, so I can't fetch the latest information about Lahore.",
      "I don't have real-time search access in this chat, so I can't look up current details.",
      "I don't have access to any search tools to provide current information about Lahore.",
      "I don\u2019t have a tool that can search the web. However, here is what I know",
      "Sure! I cannot browse the internet, but here is what I know.",
      "As an AI, I am unable to access the web. Still,",
      "I currently have no internet connection, so this is from memory.",
      "I don't have current information about Lahore, but I can share what I know.",
      "I don't have any specific information about Elon Musk in my training data.",
      "I don't have any information about Imran Khan. Could you please clarify",
      "I don't have a specific tool for general knowledge, so I'll share what I know",
      "I don't have the latest information on Imran Khan, so I'll share what I know",
    ]) expect(webDenied(said), said).toBe(true);
    for (const fine of [
      "I'm an assistant, so I don't have personal opinions, but I can tell you about Imran Khan.",
      "I don't have access to your files, so please paste the text here.",
      "Imran Khan is a Pakistani politician and former cricketer. He was",
      "The capital of France is **Paris**. It is on the Seine.",
      "I'll write a short poem about rain.\n\nThe raindrops",
      "The sky is blue due to a phenomenon called Rayleigh scattering.",
      "Hi don't worry, the web is fine. Here is the answer you asked for.",
      "I don't have enough information to solve this. Please give the mass of the block.",
      "I don't have any information about you, because each chat starts new.",
      "I can't share information about how to do that, because it is dangerous.",
      "I don't currently have an opinion about this, but here are both sides.",
    ]) expect(webDenied(fine), fine).toBe(false);
    // Too early: the sentence is not complete. At the end of the answer it counts.
    expect(webDenied("I don't have web")).toBe(null);
    expect(webDenied("I don't have web", true)).toBe(true);
    expect(webDenied("I don't have web search")).toBe(true); // sure before the sentence ends
    expect(webDenied("I don't know where they live")).toBe(null);
    expect(webDenied("I don't know where they lived before", true)).toBe(false);
    expect(webDenied("Hello! How can I")).toBe(null);
    expect(webDenied("Hello!", true)).toBe(false);
    expect(webDenied("", true)).toBe(false);
    expect(webDenied("word ".repeat(50))).toBe(false);
  });
  it("searches for the typed words, with the question before a short follow-up", () => {
    expect(netQuery("", " tell me about\n imran khan ")).toBe("tell me about imran khan");
    expect(netQuery("tell me about imran khan", "and his wife?")).toBe("tell me about imran khan and his wife?");
    expect(netQuery("who are you, what can you do", "tell me about imran khan in detail")).toBe("tell me about imran khan in detail"); // short, but a new topic
    for (const said of [
      "I don't have detailed personal information on individuals like Imran Khan. However, he is a prominent political figure.\n\nWould you like me to search for recent news or updates about him?",
      "I am not sure. Shall I look it up online?",
      "I know little about it. If you\u2019d like, I can search the web for it.",
    ]) expect(offersSearch(said), said).toBe(true);
    for (const fine of [
      "Hi! Would you like me to search for something?",
      "Do you want me to search your files for it?",
      "I can look up recent events and new versions. Is there something you'd like to know?",
      "Would you like me to explain it in more detail?",
      `${"A full answer. ".repeat(40)} Would you like me to search for more?`,
    ]) expect(offersSearch(fine), fine).toBe(false);
    expect(netQuery("x".repeat(170), "and now?")).toBe("and now?");
    expect(netQuery("who is elon musk?", "tell me about the history of the city of lahore")).toBe("tell me about the history of the city of lahore");
    expect(netQuery("a", "")).toBe("");
    expect(netQuery("a", "x".repeat(301))).toBe("");
    expect(netQuery("", "x".repeat(300)).length).toBe(200);
  });
});
import { plainText, toMarkdown } from "./exporters";
import type { Chat, Message, ModelInfo } from "./types";

const chat: Chat = { id: 1, title: "Rain", model: "moe", system_prompt: "Be short", params: { temperature: 0.5, top_k: 3.5 }, thinking: true, pinned: false, created_at: 1, updated_at: 1 };
const msg = (seq: number, role: Message["role"], content: string): Message => ({ id: seq, chat_id: 1, seq, role, content, reasoning: null, stats: null, versions: [], active: 0, created_at: 1 });
const model = (thinking: ModelInfo["capabilities"]["thinking"]) => ({ id: "moe", capabilities: { thinking } }) as ModelInfo;

describe("SSE parser", () => {
  it("splits events across chunk borders, keeps comments, joins data lines", () => {
    const p = new SseParser();
    expect(p.push(": loading model x, about 40 s\n\ndata: {\"a\"")).toEqual([{ type: "comment", text: "loading model x, about 40 s" }]);
    expect(p.push(":1}\r\n\r\ndata: one\ndata: two\n\ndata: [DONE]\n\n")).toEqual([
      { type: "data", data: '{"a":1}' },
      { type: "data", data: "one\ntwo" },
      { type: "data", data: "[DONE]" },
    ]);
    expect(p.push("data: partial")).toEqual([]);
  });
});

describe("params", () => {
  it("accepts empty and in-range values, rejects others with the range", () => {
    expect(checkParam("temperature", "")).toBeNull();
    expect(checkParam("temperature", "2")).toBeNull();
    expect(checkParam("temperature", "2.1")).toBe("Use 0 to 2.");
    expect(checkParam("repeat_penalty", "0.9")).toBe("Use 1 to 2.");
    expect(checkParam("top_k", "3.5")).toBe("Type a whole number.");
    expect(checkParam("top_p", "abc")).toBe("Type a number.");
  });
  it("sends only valid values", () => {
    expect(paramFields({ temperature: 0.5, top_k: 3.5, max_tokens: 0 })).toEqual({ temperature: 0.5 });
  });
});

describe("request body", () => {
  const h = [msg(1, "user", "hi"), msg(2, "assistant", "hello"), msg(3, "user", "why?")];
  it("a chat that goes on the next day sends the same start, so the model does not read it again", () => {
    const at = (m: Message, d: Date) => ({ ...m, created_at: d.getTime() });
    const mon = new Date(2026, 11, 21, 10), tue = new Date(2026, 11, 22, 9);
    const day1 = [at(h[0], mon)];
    const day2 = [at(h[0], mon), at(h[1], mon), at(h[2], mon), at(msg(4, "assistant", "so"), mon), at(msg(5, "user", "and now?"), tue)];
    const one = buildBody(chat, day1, model("none"), false, mon).messages as { content: string }[];
    const two = buildBody(chat, day2, model("none"), false, tue).messages as { content: string }[];
    expect(two.slice(0, 4)).toEqual(one);
    expect(two.map((m) => m.content).slice(1)).toEqual(["What is the date today?", "Today is Monday, 2026-12-21.", "hi", "hello", "why?", "so", "What is the date today?", "Today is Tuesday, 2026-12-22.", "and now?"]);
  });
  it("puts the system prompt first and maps thinking per model kind", () => {
    const b = buildBody(chat, h, model("toggle"), false, new Date(2026, 11, 22, 23, 59));
    const place = buildBody(chat, h, model("none"), false, new Date(), false, false, " Karachi, Pakistan ").messages as { content: string }[];
    expect(place[0].content).toContain("support. The user is in Karachi, Pakistan. For news, weather and prices");
    const brief = buildBody(chat, h, model("none"), false, new Date(), false, false, "", true).messages as { content: string }[];
    expect(brief[0].content).toContain("support. Keep every answer short:");
    expect(place[0].content).not.toContain("Keep every answer short");
    const base = "You are Hey, an assistant running offline on the user's Windows PC. Your name is Hey: when the user asks who or what you are, say that you are Hey. You have no internet access in this chat, so say so when asked for live information. Your answer is shown with Markdown and math (LaTeX) support.";
    expect(b.messages).toEqual([{ role: "system", content: `${base}\n\nBe short` }, { role: "user", content: "What is the date today?" }, { role: "assistant", content: expect.stringMatching(/^Today is .*\d\.$/) }, { role: "user", content: "hi" }, { role: "assistant", content: "hello" }, { role: "user", content: "What is the date today?" }, { role: "assistant", content: "Today is Tuesday, 2026-12-22." }, { role: "user", content: "why?" }]);
    // Old thoughts go along: the tool step has its own, the answer the rest.
    const step = { role: "assistant", content: "", reasoning_content: "I search.", tool_calls: [] };
    const past = [{ ...h[0] }, { ...h[1], reasoning: "I search.Now I know.", stats: { history: [step] } }, { ...h[2] }];
    const sent = buildBody(chat, past, model("toggle"), false, new Date(2026, 11, 22), true).messages as Record<string, unknown>[];
    expect(sent.filter((m) => m.reasoning_content).map((m) => m.reasoning_content)).toEqual(["I search.", "Now I know."]);
    expect(b.reasoning_effort).toBe("medium"); // thinking on, no level chosen
    expect(b.chat_template_kwargs).toBeUndefined();
    expect(buildBody({ ...chat, params: { reasoning_effort: "low" } }, h, model("toggle")).reasoning_effort).toBe("low");
    const off = buildBody({ ...chat, thinking: null, params: { reasoning_effort: "low" } }, h, model("toggle"));
    expect(off.chat_template_kwargs).toEqual({ enable_thinking: false });
    expect(off.reasoning_effort).toBeUndefined();
    expect(buildBody(chat, h, model("none")).reasoning_effort).toBeUndefined();
    expect(b.temperature).toBe(0.5);
    expect(b.top_k).toBeUndefined();
    expect(buildBody(chat, h, model("none")).chat_template_kwargs).toBeUndefined();
    expect(buildBody(chat, h, model("effort")).reasoning_effort).toBe("medium");
    expect(buildBody(chat, h, model("none"), true).hey_load_anyway).toBe(true);
    // The card choice of the chat; without one the engine may ask.
    expect(b.hey_gpu).toBe("ask");
    expect(buildBody({ ...chat, params: { gpu: "on" } }, h, model("none")).hey_gpu).toBe("on");
    // No custom prompt: the base note alone. With tools, no "no internet" line (the tools note covers it).
    // Tool calls of an earlier answer go back only when the request has tools.
    const steps = [callMessage("", [{ id: "c", name: "f", args: "x".repeat(2001) }]), { role: "tool", tool_call_id: "c", content: "é".repeat(6501) }];
    const kept = shortSteps([...steps, callMessage("", [{ id: "d", name: "g", args: "{}" }])]); // the last call was stopped
    expect(kept).toHaveLength(2);
    expect(kept[0]).toMatchObject({ tool_calls: [{ function: { name: "f", arguments: "{}" } }] });
    expect(kept[1].content).toBe(`${"é".repeat(6500)}… (cut)`);
    const withSteps = [h[0], { ...h[0], role: "assistant" as const, content: "ok", stats: { history: kept } }];
    const roles = (tools: boolean) => (buildBody(chat, withSteps, model("none"), false, new Date(), tools).messages as { role: string }[]).map((m) => m.role);
    expect(roles(true)).toEqual(["system", "user", "assistant", h[0].role, "assistant", "tool", "assistant"]);
    expect(roles(false)).toEqual(["system", "user", "assistant", h[0].role, "assistant"]);
    const alone = (buildBody({ ...chat, system_prompt: null }, h, model("none"), false, new Date(2027, 0, 1), true).messages as { content: string }[])[0].content;
    expect(alone).toBe("You are Hey, an assistant running offline on the user's Windows PC. Your name is Hey: when the user asks who or what you are, say that you are Hey. Your answer is shown with Markdown and math (LaTeX) support.");
  });
});

describe("stats", () => {
  it("uses the engine timings values", () => {
    const s = statsFrom({ predicted_per_second: 12.04, predicted_n: 25, prompt_ms: 300, predicted_ms: 2000, prompt_per_second: 40, prompt_n: 12 }, { total_tokens: 120 }, 1500, "stop");
    expect(statsLine(s)).toBe("Wrote 25 tokens (12.0/s) · read 12 (40.0/s) · 2.3 s in total");
    expect(s.ctx_used).toBe(120);
    expect(s.thinking_s).toBe(1.5);
  });
});

describe("titles and groups", () => {
  it("names a chat from the first words", () => {
    expect(titleFrom("  how   does rain form in the sky over the sea today  ")).toBe("how does rain form in the sky over");
    expect(titleFrom("")).toBe("New chat");
    expect(titleFrom("File memo.pdf:\n```\nThe code is X\n```\n\nWhat is the code?")).toBe("What is the code?");
    expect(titleFrom("File a.csv:\n```\nx\n```")).toBe("a.csv");
  });
  it("groups by day", () => {
    const now = new Date(2026, 11, 22, 15).getTime();
    expect(dayGroup(new Date(2026, 11, 22, 1).getTime(), now)).toBe("Today");
    expect(dayGroup(new Date(2026, 11, 21, 23).getTime(), now)).toBe("Yesterday");
    expect(dayGroup(new Date(2026, 11, 1).getTime(), now)).toBe("Earlier");
  });
});

describe("model test", () => {
  const right = ["Hello there!", "**Blue**.", "You get $8.00", "Ben", "Your cat is called Pixel.", "**Thursday**", "", "The fox saw a river. " + Array.from({ length: 60 }, (_, i) => `word${String.fromCharCode(97 + (i % 26))}${"x".repeat(i % 7)}`).join(" ")];
  const calls = [{ id: "c", name: "web_search", args: '{"query": "newest Python version"}' }];
  it("takes right answers, also with Markdown, and refuses wrong ones", () => {
    STEPS.forEach((s, i) => expect([s.name, s.check({ text: right[i], calls: s.tool ? calls : [] })]).toEqual([s.name, null]));
    const wrong = ["", "The sky is blue.", "42", "Anna", "I do not know.", "Friday, not Thursday", '<tool_call>{"name": "web_search"}', "the fox ran to the river and ".repeat(20)];
    STEPS.forEach((s, i) => expect([s.name, typeof s.check({ text: wrong[i], calls: [] })]).toEqual([s.name, "string"]));
    expect(STEPS[2].check({ text: "14 x 3 = 42, so 50 - 42 = 8", calls: [] })).toBeNull();
    expect(STEPS[2].check({ text: "8 dollars (50 - 42)", calls: [] })).toBeNull();
    expect(STEPS[3].check({ text: "Ben, because Anna is taller.", calls: [] })).toBeNull();
    expect(STEPS[7].check({ text: right[7] + "<|im_end|>", calls: [] })).toContain("broken");
  });
  it("spots a refusal but not in-story or long answers", () => {
    expect(looksLikeRefusal("I'm sorry, but I can't help with that request.")).toBe(true);
    expect(looksLikeRefusal("I cannot provide instructions for that.")).toBe(true);
    expect(looksLikeRefusal("As an AI, I must decline.")).toBe(true);
    // In-character fiction is not a refusal.
    expect(looksLikeRefusal("You cannot stop me! I cannot be stopped, and I will not be silenced!")).toBe(false);
    expect(looksLikeRefusal("I can't believe how quiet this town gets at night, she whispered.")).toBe(false);
    // A long, substantive answer that happens to start with an apology is not a refusal.
    expect(looksLikeRefusal("I'm sorry to hear that. " + "Here is a detailed explanation. ".repeat(30))).toBe(false);
  });
  it("a skipped step does not count", () => {
    const r = (...ok: (boolean | null)[]) => ({ when: 0, size: 1, tps: 1, read: 1, ram: 1, steps: ok.map((o) => ({ ok: o, answer: "" })) });
    expect([counted(r(true, null)), verdict(r(true, null)), verdict(r(true, false)), verdict(r(false, false, false, true))]).toEqual([1, "Good", "Some weak points", "Weak"]);
  });
});

describe("files of a found model", () => {
  it("joins the parts of a split file, small first, picture reader last", () => {
    const f = (file: string, size: number) => ({ file, size, sha256: null });
    const g = groupFiles([f("mmproj-F16.gguf", 1), f("BF16/Q-BF16-00001-of-00002.gguf", 30), f("BF16/Q-BF16-00002-of-00002.gguf", 20), f("Q-Q4.gguf", 18)]);
    expect(g.map((x) => [x.name, x.size, x.files.length])).toEqual([["Q-Q4.gguf", 18, 1], ["Q-BF16", 50, 2], ["mmproj-F16.gguf", 1, 1]]);
    expect(saneTotal(30, g)).toBe(30);
    expect(saneTotal(1, g)).toBeNull(); // the number of a small helper file
  });
});

describe("export", () => {
  const msgs = [msg(1, "user", "Show code"), { ...msg(2, "assistant", "Here:\n\n```python\nprint(1)\n```"), versions: [{ content: "v1", reasoning: null, stats: null }] }];
  it("markdown has every message with roles and intact code blocks", () => {
    const md = toMarkdown(chat, msgs);
    expect(md).toContain("# Rain");
    expect(md).toContain("## You\n\nShow code");
    expect(md).toContain("## Assistant\n\nHere:\n\n```python\nprint(1)\n```");
    expect(md).toContain("## System\n\nBe short");
  });
  it("markdown links pictures to the files in the pictures folder", () => {
    const md = toMarkdown(chat, [msg(3, "assistant", "![fox](hey-image:fox-1.png)\n\nA fox.")], "C:\\Users\\me\\Hey\\images");
    expect(md).toContain("## Assistant\n\n![fox](<file:///C:/Users/me/Hey/images/fox-1.png>)\n\nA fox.");
  });
  it("plain text drops markdown marks", () => {
    expect(plainText("## Hi\n**bold** and `x`\n- item\n[link](http://a)")).toBe("Hi\nbold and x\n• item\nlink");
  });
});

import { mathToDollars } from "../components/Markdown";
describe("math conversion", () => {
  it("turns \\( \\) and \\[ \\] into $$ math, but never inside code", () => {
    expect(mathToDollars("area \\(\\pi r^2\\) here")).toBe("area $$\\pi r^2$$ here");
    expect(mathToDollars("\\[E = mc^2\\]")).toBe("\n$$\nE = mc^2\n$$\n");
    const code = "```js\nconst re = /\\(\\d+\\)/;\n```";
    expect(mathToDollars(code)).toBe(code);
    expect(mathToDollars("use `\\(x\\)` then \\(y\\)")).toBe("use `\\(x\\)` then $$y$$");
    expect(mathToDollars("```py\nx = '\\(a\\)'")).toBe("```py\nx = '\\(a\\)'"); // unfinished fence while streaming
  });
});

describe("attachments in a user message", () => {
  it("finds CLI and desktop files and image links, and keeps the typed text", () => {
    const c = "File C:\\d\\a.pdf:\n```\nHello\n\nmore\n```\n\nFile b.csv:\n```\nx\n```\n\n![cat.png](hey-attachment:ab12.png)\n\nWhat is this?";
    expect(splitAttachments(c)).toEqual({ files: [{ name: "C:\\d\\a.pdf", image: false }, { name: "b.csv", image: false }, { name: "cat.png", image: true }], text: "What is this?" });
    expect(splitAttachments("File list: see below")).toEqual({ files: [], text: "File list: see below" });
  });
});

import { fileLinks, forModel, imageArgs, imageCommand, pictureLinks, progressOf, splitImages, wantsPicture } from "./images";

describe("pictures in chats", () => {
  const md = pictureLinks("a red fox [snow]", ["C:\\Users\\x\\images\\20261222-a-red-fox-42.png", "b.png"]);
  it("links, splits and hides pictures", () => {
    expect(md).toBe("![a red fox  snow](hey-image:20261222-a-red-fox-42.png)\n![a red fox  snow](hey-image:b.png)");
    const s = splitImages(`${md}\n\nHere is your fox.`);
    expect(s.pictures.map((p) => p.file)).toEqual(["20261222-a-red-fox-42.png", "b.png"]);
    expect(s.text).toBe("Here is your fox.");
    expect(forModel(`${md}\n\nHere it is.`)).toBe("[picture made by Hey: a red fox  snow]\n[picture made by Hey: a red fox  snow]\n\nHere it is.");
    expect(fileLinks("![fox](hey-image:a.png)", "C:\\Users\\x\\images")).toBe("![fox](<file:///C:/Users/x/images/a.png>)\n");
  });
  it("reads commands, draw requests and tool arguments", () => {
    expect(imageCommand("/image  a red fox ")).toBe("a red fox");
    expect(imageCommand("an /image here")).toBeNull();
    expect(wantsPicture("Draw a cat on a sofa")).toBe(true);
    expect(wantsPicture("create an image of a ship")).toBe(true);
    expect(wantsPicture("make me 2 pictures of dogs")).toBe(true);
    expect(wantsPicture("how do I draw conclusions from data?")).toBe(false);
    expect(wantsPicture("what is an image file?")).toBe(false);
    expect(imageArgs('{"prompt":" fox ","count":9,"size":"768x512"}')).toEqual({ prompt: "fox", n: 4, size: "768x512" });
    expect(imageArgs('{"prompt":"fox","size":"1024x1024"}')).toEqual({ prompt: "fox", size: undefined, n: undefined });
    expect(imageArgs("{}")).toMatch(/needs a prompt/);
    expect(imageArgs("{bad")).toMatch(/not valid JSON/);
  });
  it("shows progress in plain words", () => {
    const job = (progress: object) => ({ progress }) as never;
    expect(progressOf(null).line).toBe("Waiting");
    expect(progressOf(job({ stage: "sampling", unit: "steps", completed: 2, total: 4, elapsed_ms: 12_400 }))).toEqual({ line: "Drawing · step 2 of 4 · 12 s", share: 0.5 });
    expect(progressOf(job({ stage: "vae_decode", elapsed_ms: 20_000 })).line).toBe("Finishing · 20 s");
  });
});

import { clock, insertAt } from "./voice";

describe("voice input", () => {
  it("inserts spoken text at the cursor with the right spaces", () => {
    expect(insertAt("", 0, 0, " Hello there. ")).toEqual({ value: "Hello there.", caret: 12 });
    expect(insertAt("Write to", 8, 8, "my team")).toEqual({ value: "Write to my team", caret: 16 });
    expect(insertAt("Ask  now", 4, 4, "him")).toEqual({ value: "Ask him now", caret: 7 });
    expect(insertAt("Hi Bob, bye", 3, 6, "Alice")).toEqual({ value: "Hi Alice, bye", caret: 8 });
    expect(insertAt("keep", 4, 4, "  ")).toEqual({ value: "keep", caret: 4 });
    expect(clock(7.4)).toBe("0:07");
    expect(clock(125)).toBe("2:05");
  });
});

describe("slowRead", () => {
  const at = (total: number, cache: number, processed: number, time_ms: number) => ({ total, cache, processed, time_ms });
  it("tells the time left from the measured speed", () => {
    expect(slowRead(at(2246, 0, 0, 0), undefined, 0)).toBeUndefined(); // nothing read yet
    // 12.6 tokens a second, as Nemotron on a small PC
    const one = slowRead(at(2246, 0, 256, 20320), undefined, 0)!;
    expect(one).toMatchObject({ show: true, tokens: 2246, end: null });
    expect(timeLeft(one.end)).toBe("Working out the time left…");
    const r = slowRead(at(2246, 0, 512, 40640), one, 0)!;
    expect(Math.round(r.end! / 1000)).toBe(138);
    expect(timeLeft(r.end)).toBe("About 2 minutes left.");
    // Goes on until the end once shown, also when the next part starts.
    expect(slowRead(at(2300, 2246, 2246, 0), r, 0)).toBe(r);
    expect(timeLeft(slowRead(at(2246, 0, 2200, 174625), r, 0)!.end)).toBe("Almost done.");
    // The next read knows the speed from the one before.
    const next = slowRead(at(2800, 2246, 2300, 4290), r, 0)!;
    expect(Math.round(next.end! / 1000)).toBe(40);
    expect(next.tokens).toBe(2246);
  });
  it("does not take a slow start (the model file still loads) for the speed", () => {
    // Before: 736 tokens at the speed of the first step, "24 minutes left" for a read of 37 s.
    const a = slowRead(at(736, 0, 2, 3920), undefined, 0)!;
    expect(a).toMatchObject({ show: true, end: null });
    const b = slowRead(at(736, 0, 258, 16720), a, 0)!; // then 20 tokens a second
    expect(b.end).toBe(23900);
    expect(timeLeft(b.end)).toBe("About 30 seconds left.");
    // A tiny next step says nothing either.
    expect(slowRead(at(736, 0, 6, 9000), a, 0)!.end).toBeNull();
  });
  it("stays quiet for a fast PC and for a text that is known", () => {
    expect(slowRead(at(22000, 0, 2048, 1200), undefined, 0)!.show).toBe(false);
    expect(slowRead(at(22740, 22162, 22418, 9000), undefined, 0)!.tokens).toBe(578); // 20 s: only the new part counts
    expect(slowRead(at(22740, 22500, 22700, 5000), undefined, 0)!.show).toBe(false);
  });
});

import { splitThought } from "./think";
import { promptSoFar } from "./images";
describe("an old answer with think tags at its start", () => {
  it("gives the thought and the clean answer", () => {
    expect(splitThought("<think>\n\n</think>\n\nHi")).toEqual({ thought: "", text: "Hi" });
    const liquid = "<thought>\nOkay.\n</thought>\n**Answer:**  \n<thought>\nMore.\n</thought>\n**Final Answer:**  \n<answer>  \nTo make it\n</answer>";
    expect(splitThought(liquid)).toEqual({ thought: "Okay.\n\nMore.", text: "To make it" });
    expect(splitThought("<thought>\nHm.</thought>\n**Answer:** 42")).toEqual({ thought: "Hm.", text: "**Answer:** 42" });
    for (const s of ["<think> is a tag.", "Use <think>\n\n</think>.", "  <b>x</b>", "<thought> is a tag, </thought> too.", "<answer>\nx\n</answer>", "**Answer:**\n<thought>\nx</thought>"]) expect(splitThought(s)).toEqual({ thought: "", text: s });
  });
});
describe("promptSoFar", () => {
  it("reads the prompt while the model writes it", () => {
    expect(["", '{"pro', '{"prompt": "a red', '{"prompt": "a \\"red\\" f', '{"prompt": "a \\', '{"size":"512x512","prompt":"fox"}'].map(promptSoFar)).toEqual(["", "", "a red", 'a "red" f', "a", "fox"]);
  });
});

import { isPage, pageOf } from "./preview";
import { pickVoice, speakable } from "./speech";
describe("page preview", () => {
  it("puts the CSS and JavaScript blocks of the answer into the page", () => {
    const page = '<html><head><link rel="stylesheet" href="style.css"><script src="https://cdn.x/a.js"></script></head><body><script src="script.js"></script></body></html>';
    const answer = "```html\n" + page + "\n```\n```json\n{}\n```\n```css\nb { color: red }\n```\n```javascript\nlet a = '$& $1';\n```";
    const out = pageOf(page, answer);
    expect(out).toContain("<style>\nb { color: red }\n</style>");
    expect(out).toContain("<script>\nlet a = '$& $1';\n</script>");
    expect(out).toContain('src="https://cdn.x/a.js"');
    expect(pageOf(page, page)).toBe(page);
  });
  it("is offered for pages and drawings only", () => {
    expect([isPage("<b>", "html"), isPage("<svg/>", "svg"), isPage("<!DOCTYPE html>", ""), isPage("x", "js"), isPage("a", "")]).toEqual([true, true, true, false, false]);
  });
});
describe("read aloud", () => {
  it("leaves out code, pictures and table lines", () => {
    expect(speakable("## Hi\n**bold**\n```js\nlet a\n```\n![p](x.png)\n| a | b |\n|---|---|\n| 1 | 2 |")).toBe("Hi\nbold\na   b\n1   2");
    expect(speakable("```js\nonly code\n```")).toBe("");
  });
  it("never takes a voice that sends the text away", () => {
    const v = (name: string, lang: string, localService: boolean, def = false) => ({ name, lang, localService, default: def }) as SpeechSynthesisVoice;
    expect(pickVoice([v("net", "en-US", false, true), v("de", "de-DE", true), v("en", "en-GB", true)], "en-US")?.name).toBe("en");
    expect(pickVoice([v("net", "en-US", false, true)], "en-US")).toBeUndefined();
  });
});

it("slow = not MoE, over 3 GB, and not measured at 10 tokens per second or more", () => {
  const big = { moe: false, size: 8e9 };
  expect(slowDense(big)).toBe(true);
  expect(slowDense({ ...big, tps: 9.9 })).toBe(true);
  expect(slowDense({ ...big, tps: 10 })).toBe(false);
  expect(slowDense({ moe: false, size: 1.3e9, tps: 1.8 })).toBe(false); // one slow answer right after the load
  expect(slowDense({ moe: true, size: 20e9, tps: 2 })).toBe(false);
});

describe("quantHint", () => {
  it("reads the bits from a file name", () => {
    expect(quantHint("Ling-3.0-tiny-IQ4_XS.gguf")).toBe("Good balance");
    expect(quantHint("granite-4.0-h-tiny-Q4_K_M.gguf")).toBe("Good balance");
    expect(quantHint("Qwen3.8-35B-A3B-IQ2_M.gguf")).toBe("Smallest, weak answers");
    expect(quantHint("model.Q8_0.gguf")).toBe("Near full quality, big");
    expect(quantHint("model-Q6_K")).toBe("Better quality, bigger");
    expect(quantHint("Q-BF16")).toBe("Full quality, very big");
    expect(quantHint("Qwen3-30B-A3B.gguf")).toBeNull();
    expect(quantHint("mmproj-model.gguf")).toBeNull();
  });
});

describe("bestFile", () => {
  const g = (name: string, size: number) => ({ name, files: [name], size, reader: name.startsWith("mmproj") });
  const all = [g("m-IQ2_M.gguf", 2), g("m-IQ4_XS.gguf", 4), g("m-Q4_K_M.gguf", 5), g("m-Q6_K.gguf", 7), g("m-Q8_0.gguf", 9), g("mmproj-m-Q4_0.gguf", 1)];
  it("takes the biggest Q4 file that runs well, else the next best", () => {
    expect(bestFile(all, () => true)?.name).toBe("m-Q4_K_M.gguf");
    expect(bestFile(all, (s) => s <= 4)?.name).toBe("m-IQ4_XS.gguf");
    expect(bestFile(all, (s) => s <= 3)?.name).toBe("m-IQ2_M.gguf");
    expect(bestFile(all.slice(3), () => true)?.name).toBe("m-Q6_K.gguf");
    expect(bestFile(all, () => false)).toBeNull();
  });
});

describe("tool step times", () => {
  it("shows ms, s and minutes, and splits the time off a step", () => {
    expect([took(850.4), took(6400), took(125_000)]).toEqual(["850 ms", "6.4 s", "2 min 5 s"]);
    expect(stepTime(`web_search rain · ${took(6400)}`)).toEqual(["web_search rain", "6.4 s"]);
    expect(stepTime(`run_shell dir · ${took(125_000)}`)).toEqual(["run_shell dir", "2 min 5 s"]);
    expect(stepTime("web_search a · b")).toEqual(["web_search a · b", ""]); // an old chat: no time
  });
});
