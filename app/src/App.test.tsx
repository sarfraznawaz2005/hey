// UI smoke tests on the web part: send, stop, regenerate, edit, export. The engine and DB are fakes.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { EngineBuilds as Builds, Compare } from "./lib/api";
import type { Chat, Download, Message, ModelInfo } from "./lib/types";

const store = vi.hoisted(() => ({ liquid: false, jobs: [] as Download[], denseSize: 4e9, hfMoe: true, known: true, unsure: false, hidden: false, pages: false, params: 8e9, portUser: null as string | null, compare: null as Compare | null, chats: [] as Chat[], msgs: [] as Message[], nextId: 1, bodies: [] as Record<string, unknown>[], mode: "ok" as "quick" | "ok" | "raised" | "quick" | "reading" | "thought" | "slow" | "writes" | "ram" | "card" | "crash" | "fail" | "denies" | "offers" | "says", saved: null as null | { name: string; text: string }, loaded: ["moe"] as string[], updateErr: null as string | null, update: { found: null, state: "", done: 0, error: null } as import("./lib/api").AppUpdateInfo, label: "main", calls: [] as string[], events: {} as Record<string, (p: unknown) => void>, names: {} as Record<string, string>, dense: false, tooBig: false, granite: false, toolsOn: false, webOn: true, toolModel: false, visionModel: false, uncensored: false, toolPlan: [] as string[], answer: null as null | ((a: string) => void), prefs: {} as Record<string, unknown>, qwen: false, pics: false, polls: 0, voiceOn: true, voiceModel: true, micBlocked: false, ocr: null as unknown as (f: File) => Promise<unknown>, formulas: true, builds: null as unknown as Builds, long: false, halt: () => {}, gate: null as null | Promise<void>, ahead: [] as Record<string, unknown>[], offline: false, card: null as null | { name: string; good: boolean }, restartGate: null as null | Promise<void> }));

vi.mock("./lib/api", async () => {
  const { CATALOG } = await import("./lib/catalog");
  class ApiError extends Error {
    constructor(message: string, public status = 0, public code = "", public param: string | null = null) { super(message); }
  }
  const model: ModelInfo = {
    id: "moe", display_name: "Test MoE", moe: true, loaded: true, status: "loaded", context_length: 8192, max_context: 32768, size_bytes: 4e9, quant: "Q4_K_M",
    params: { total: 7e9, active: 1e9, label: "7B" }, capabilities: { thinking: "toggle", tools: false, vision: false }, load_estimate_s: 10, error: null,
    arch: "granitehybrid", file: "moe.gguf", last_used: Math.round(Date.now() / 1000) - 7200, median_tps: 21.4,
  };
  const sorted = () => [...store.chats].sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updated_at - a.updated_at);
  let clock = Date.now();
  const db = {
    listChats: async (q?: string) => sorted().filter((c) => !q || c.title.includes(q) || store.msgs.some((m) => m.chat_id === c.id && m.content.includes(q))),
    getChat: async (id: number) => {
      const c = store.chats.find((x) => x.id === id);
      return c ? [c, store.msgs.filter((m) => m.chat_id === id).sort((a, b) => a.seq - b.seq)] : null;
    },
    createChat: async (c: Partial<Chat>) => {
      const chat = { title: "New chat", model: null, system_prompt: null, params: {}, thinking: null, pinned: false, ...c, id: store.nextId++, created_at: clock, updated_at: clock++ } as Chat;
      store.chats.push(chat);
      return chat;
    },
    updateChat: async (id: number, p: Partial<Chat>) => { Object.assign(store.chats.find((c) => c.id === id)!, p); },
    deleteChat: async (id: number) => { store.chats = store.chats.filter((c) => c.id !== id); store.msgs = store.msgs.filter((m) => m.chat_id !== id); },
    deleteChats: async (ids: number[]) => { store.chats = store.chats.filter((c) => c.pinned || !ids.includes(c.id)); },
    saveMessage: async (m: Partial<Message>) => {
      const full = { id: 0, reasoning: null, stats: null, versions: [], active: 0, created_at: clock, ...m } as Message;
      if (full.id) store.msgs = store.msgs.map((x) => (x.id === full.id ? full : x));
      else {
        full.id = store.nextId++;
        full.seq = Math.max(0, ...store.msgs.filter((x) => x.chat_id === full.chat_id).map((x) => x.seq)) + 1;
        store.msgs.push(full);
      }
      store.chats.find((c) => c.id === full.chat_id)!.updated_at = clock++;
      return full;
    },
    deleteMessage: async (id: number) => { store.msgs = store.msgs.filter((m) => m.id !== id); },
    deleteMessagesAfter: async (chatId: number, seq: number) => { store.msgs = store.msgs.filter((m) => m.chat_id !== chatId || m.seq <= seq); },
  };
  async function* chatStream(body: Record<string, unknown>, signal: AbortSignal) {
    store.bodies.push(structuredClone(body));
    if (body.tool_choice) {
      if (store.toolPlan.length) {
        yield { type: "tool_call" as const, index: 0, id: "own", name: (body.tool_choice as { function: { name: string } }).function.name, args: '{"query":"Imran Khan biography"}' };
        store.toolPlan = [];
        yield { type: "finish" as const, reason: "tool_calls" };
        return;
      }
      yield { type: "content" as const, text: "Well, " };
      store.calls.push("forced round written to the end");
      return;
    }
    if (store.mode === "denies" && (body.messages as { role: string }[]).at(-1)!.role !== "tool") {
      for (const t of ["I don't have a web ", "search tool available, but I can share what I know. ", "He is a politician."]) yield { type: "content" as const, text: t };
      store.calls.push("denial written to the end");
      yield { type: "finish" as const, reason: "stop" };
      return;
    }
    if (store.mode === "offers" && (body.messages as { role: string }[]).at(-1)!.role !== "tool") {
      yield { type: "warning" as const, text: "Model 'moe' is not a MoE model. It can be slow on this CPU." };
      yield { type: "content" as const, text: "He is a well-known politician. Would you like me to search for recent news about him?" };
      yield { type: "finish" as const, reason: "stop" };
      return;
    }
    // Tool test: the first round asks for the planned tools, in pieces like llama-server streams them.
    const lastMsg = (body.messages as { role: string; content: string }[]).at(-1)!;
    if (store.mode !== "thought" && store.toolPlan.length && body.tools && lastMsg.role !== "tool" && !String(lastMsg.content).startsWith("Answer my question now")) {
      if (store.mode === "says") yield { type: "content" as const, text: "I look first." };
      for (const [i, name] of store.toolPlan.entries()) {
        yield { type: "tool_call" as const, index: i, id: `c${i}`, name };
        yield { type: "tool_call" as const, index: i, args: name === "generate_image" ? '{"prompt": "a red fox"' : '{"path"' };
        if (store.mode === "writes") await new Promise((r) => setTimeout(r, 400));
        yield { type: "tool_call" as const, index: i, args: name === "generate_image" ? "}" : ': "."}' };
      }
      yield { type: "finish" as const, reason: "tool_calls" };
      return;
    }
    if (store.mode === "raised") yield { type: "warning" as const, text: "This chat needs more room, so Hey raised the context of Test MoE to 32768 tokens for now. Your setting stays 8192." };
    if (store.mode === "quick" && !body.hey_read_all) yield { type: "warning" as const, text: "Quick read: Hey read the parts of your file that fit your question (2500 of 33000 characters), not all of it." };
    if (store.mode === "thought") yield { type: "reasoning" as const, text: "No tool needed." };
    if (store.mode === "reading") {
      yield { type: "progress" as const, p: { total: 2246, cache: 0, processed: 256, time_ms: 40320 } };
      yield { type: "progress" as const, p: { total: 2246, cache: 0, processed: 512, time_ms: 60640 } };
      await new Promise((r) => setTimeout(r, 300));
    }
    if (store.mode === "ram") throw new ApiError("Model 'moe' needs about 9.0 GB free RAM, 2.0 GB free.", 507, "insufficient_memory");
    if (store.mode === "card") throw new ApiError("Model 'moe' needs about 4.6 GB on the graphics card, and 3.8 GB are free.", 409, "card_too_small");
    const n = store.bodies.length;
    // Model test: the logic question works only with thinking on.
    const smart = body.reasoning_effort === "medium" && String((body.messages as { content: string }[]).at(-1)!.content).includes("Who is the shortest");
    for (const t of smart ? ["Ben"] : ["Answer ", `number ${n}`]) {
      if (store.mode === "slow" && t !== "Answer ") await new Promise((r, j) => { const t = setTimeout(r, 5000); signal.addEventListener("abort", () => { clearTimeout(t); j(new DOMException("aborted", "AbortError")); }); });
      yield { type: "content" as const, text: t };
      if (store.mode === "crash") throw new TypeError("network error");
    }
    yield { type: "finish" as const, reason: "stop" };
    yield { type: "usage" as const, usage: { total_tokens: 42 } };
    yield { type: "timings" as const, timings: { predicted_per_second: 15, predicted_n: 2, prompt_ms: 100, predicted_ms: 200, prompt_per_second: 50, prompt_n: 10 } };
  }
  const saveFile = async (name: string, text: string) => { store.saved = { name, text }; return "C:\\x\\" + name; };
  const win = {
    label: () => store.label,
    visible: async () => !store.hidden,
    hide: async () => { store.calls.push("hide"); },
    pin: async (on: boolean) => { store.calls.push(`pin ${on}`); },
    hold: async (on: boolean) => { store.calls.push(`hold ${on}`); },
    preview: async (html: string) => { store.calls.push(`preview ${html}`); return "about:blank"; },
    openLink: async (u: string) => { store.calls.push(`link ${u}`); },
    openFull: async (id: number) => { store.calls.push(`full ${id}`); },
  };
  const onEvent = async (name: string, cb: (p: unknown) => void) => { store.events[name] = cb; return () => {}; };
  const tools = {
    info: async () => ({ on: store.toolsOn, web: store.webOn, schemas: [{ type: "function", function: { name: "list_dir" } }, { type: "function", function: { name: "run_shell" } }, ...(store.pages ? [{ type: "function", function: { name: "web_search" } }] : [])], note: "TOOL NOTE", web_schemas: [{ type: "function", function: { name: "web_search" } }, ...(store.pages ? [{ type: "function", function: { name: "web_fetch" } }] : [])], web_note: "WEB NOTE" }),
    set: async (on: boolean) => { store.toolsOn = on; store.calls.push(`tools ${on}`); },
    setWeb: async (on: boolean) => { store.webOn = on; store.calls.push(`web ${on}`); },
    call: async (chatId: number, name: string, args: string, webOnly: boolean) => {
      store.calls.push(`tool ${name} ${args}${webOnly ? " web-only" : ""}`);
      if (store.mode === "fail") return { text: "Error: no", bad_args: false, ms: 7, summary: `${name} .` };
      if (store.pages) return { text: name === "web_search" ? "Web results for 'x':\n1. A page" : "Page text", bad_args: false, ms: 7, summary: `${name} .` };
      if (name !== "run_shell") return { text: "a.txt", bad_args: false, ms: 7, summary: `${name} .` };
      // Like Rust: the question goes to the window and the call waits for the answer.
      const a = await new Promise<string>((r) => {
        store.answer = r;
        store.events["hey://tool-ask"]({ id: 7, chat_id: chatId, text: "PowerShell command:\n  dir", question: "Run?", always: "always this session" });
      });
      if (a === "yes" && store.long) await new Promise((_, no) => { store.halt = () => no("Stopped."); });
      return { text: a === "yes" ? "exit code 0" : "The user said no.", bad_args: false, ms: 7, summary: "run_shell dir" };
    },
    answer: async (id: number, a: string) => { store.calls.push(`answer ${id} ${a}`); store.answer?.(a); },
    stop: async (chatId: number) => { store.calls.push(`tool stop ${chatId}`); store.halt(); },
    openFolder: async () => {},
  };
  const other: ModelInfo = { ...model, id: "other", display_name: "Other MoE", loaded: false, status: "unloaded", file: "other.gguf", last_used: null, median_tps: null };
  const dense: ModelInfo = { ...other, id: "dense", display_name: "Dense 30B", moe: false, file: "dense.gguf" };
  const granite: ModelInfo = { ...other, id: "granite-4.0-h-tiny-Q4_K_M", display_name: "granite-4.0-h-tiny-Q4_K_M", file: "granite-4.0-h-tiny-Q4_K_M.gguf" };
  const qwen: ModelInfo = { ...other, id: "Qwen3-30B-A3B-Q4_K_M", display_name: "Qwen3 30B", file: "Qwen3-30B-A3B-Q4_K_M.gguf", size_bytes: 18e9, max_context: 40960, context_length: 8192, kv_bytes_per_token: 98304, status: "loaded" };
  const liquid: ModelInfo = { ...other, id: "LFM3-VL-2B", display_name: "Liquid Vision 2B", file: "LFM3-VL-2B/LFM3-VL-2B-Q4_K_M.gguf" };
  const listModels = async () => [model, other, ...(store.dense ? [{ ...dense, size_bytes: store.denseSize }] : []), ...(store.granite ? [granite] : []), ...(store.qwen ? [qwen] : []), ...(store.liquid ? [liquid] : [])].map((m) => (m === model && store.uncensored
    ? { ...m, id: "LFM2.5-8B-A1B-Hermes-Agentic-Coder-Abliterated-v3.i1-IQ4_XS", file: "LFM2.5-8B-A1B-Hermes-Agentic-Coder-Abliterated-v3.i1-IQ4_XS.gguf" }
    : m)).map((m) => ({ ...m, display_name: store.names[m.id] ?? m.display_name, capabilities: { ...m.capabilities, tools: store.toolModel, vision: store.visionModel } }));
  const models = {
    load: async (id: string) => { store.calls.push(`load ${id}`); },
    readAhead: async (b: Record<string, unknown>) => { store.ahead.push(b); },
    unload: async () => { store.calls.push("unload"); },
    readTexts: async () => 1.4e9,
    deleteReadTexts: async () => { store.calls.push("delete read texts"); return 0; },
    rename: async (id: string, n: string | null) => { store.calls.push(`rename ${id} ${n}`); if (n) store.names[id] = n; else delete store.names[id]; },
    setDefault: async (id: string, f: string) => { store.calls.push(`default ${f} ${id}`); },
    setCtx: async (id: string, ctx: number | null) => { store.calls.push(`ctx ${id} ${ctx}`); return { reloaded: true }; },
    setParams: async (id: string, p: Record<string, number>) => { store.calls.push(`params ${id} ${JSON.stringify(p)}`); },
    remove: async (id: string, permanent = false) => {
      if (store.tooBig && !permanent) throw new ApiError("other is 18.6 GB. The Recycle Bin of this drive keeps at most 9.4 GB, so Windows would delete it for good.", 409, "too_big_for_recycle_bin");
      store.calls.push(`remove ${id}${permanent ? " for good" : ""}`);
    },
    showInFolder: async (p: string) => { store.calls.push(`folder ${p}`); },
    downloads: async () => store.jobs,
    peek: async (src: { file?: string; url?: string; folder?: string }) => {
      const file = src.file ?? src.url!.split("/").pop()!;
      return { id: `${src.folder ? src.folder + "/" : ""}${file}`, url: src.url ?? `https://huggingface.co/x/${file}`, size: 5e9, moe: !file.includes("dense"), installed: false, arch: "dory2", known: store.unsure ? null : store.known, unsure: store.unsure };
    },
    download: async (src: { repo?: string; file?: string; folder?: string; kind?: string }) => { store.calls.push(`download ${src.repo} ${src.file} ${src.folder ?? "-"}${src.kind ? ` ${src.kind}` : ""}`); return {}; },
    control: async () => ({}),
    hfFiles: async (repo: string) => CATALOG.filter((c) => c.repo === repo).flatMap((c) => [c.file, c.mmproj ?? ""]).filter(Boolean).map((file) => ({ file, size: 5e9, sha256: null })),
    hfRepo: async () => ({ files: [{ file: "x/dense-Q4-00001-of-00002.gguf", size: 9e9, sha256: null }, { file: "x/dense-Q4-00002-of-00002.gguf", size: 9e9, sha256: null }], info: { params: 30e9, arch: "qwen3moe", context: 40960, moe: store.hfMoe, thinking: true, tools: true, license: "mit", base_model: null, updated: "2026-01-02T00:00:00Z", gated: false, downloads: 5, likes: 1 } }),
    hfSearch: async () => [{ id: "org/dense-GGUF", downloads: 5, likes: 1, known: store.known, params: store.params, created: "2026-04-01T10:00:00.000Z" }],
  };
  const basePrefs = () => ({ onboarded: true, voice: true, voice_max_secs: 120, api_port: 4747, idle_unload_minutes: 5, close_to_tray: true, start_in_tray: false, update_check: true, chat_backup: true, confirm_delete: true, read_ahead: false, models_max: 1, threads: 0, params: {}, allowed_origins: [], tool_trust: {}, api_key: null,
    system: { path: false, cli_dir: "C:\\Hey\\cli", login: "off", background: "off", stale: [] as string[] }, hf_token: false, paths: { data: "C:\\d", logs: "C:\\l", app: "C:\\Hey", images: "C:\\pics", taesd: null }, version: "0.1.0" });
  const prefs = {
    get: async () => ({ ...basePrefs(), ...store.prefs, system: { ...basePrefs().system, ...(store.prefs.system as object) } }),
    set: async (key: string, value: string) => {
      store.calls.push(`set ${key}=${value}`);
      if (key === "api_port" && value === "1") throw "api_port must be from 1024 to 65535, got '1'.";
      store.prefs[key] = value === "true" ? true : value === "false" ? false : value === "none" ? null : value === "never" ? 0 : /^\d+$/.test(value) ? Number(value) : value;
      return key === "api_port" ? ["api_port"] : [];
    },
    system: async (what: string, on: boolean) => {
      store.calls.push(`system ${what}=${on}`);
      const sys = { ...basePrefs().system, ...(store.prefs.system as object), [what]: what === "path" ? on : on ? "on" : "off" };
      store.prefs.system = sys;
      return sys;
    },
    systemFix: async () => { store.calls.push("system fix"); store.prefs.system = { stale: [] }; },
    cleanup: async (del: boolean) => { store.calls.push(`cleanup ${del}`); },
    newKey: async () => { store.prefs.api_key = "hey-abc123"; store.calls.push("new key"); return "hey-abc123"; },
    hfToken: async (t: string | null) => { store.calls.push(`hf ${t}`); store.prefs.hf_token = !!t; },
    restartEngine: async () => { store.calls.push("restart"); await store.restartGate; },
    openDir: async () => {},
    backup: async () => ({ dir: store.prefs.backup_dir ?? "C:\\d\\backups", last: store.prefs.backup_dir ? null : 1_767_250_000_000, error: store.prefs.backup_dir ? "The folder was not found." : null }),
    backups: async () => [
      { path: "C:\\d\\backups\\hey-2027-01-01.db", made: 1_798_788_000_000, bytes: 5e6, settings: true, undo: false },
      { path: "C:\\d\\backups\\hey-2026-12-31.db", made: 1_798_700_000_000, bytes: 4e6, settings: false, undo: false },
    ],
    pickBackup: async () => "E:\\old pc\\hey-2026-11-01.db",
    restoreBackup: async (path: string) => { store.calls.push(`restore ${path}`); if (path.startsWith("E:")) throw "This backup cannot be used: it is not a Hey backup."; },
    pickFolder: async () => "D:\\LLMTest\\models",
    pcInfo: async () => ({ cpu: "Intel Core i5-8250U", threads: 8, ram_total: 34e9, ram_free: 15e9, disk_free: 200e9, models_dir: "C:\\Hey\\models" }),
  };
  const engines = {
    compared: async () => store.compare,
    compare: async () => { store.calls.push("compare"); return (store.compare = { state: "running", model: "Ling", llama: "b13710", done: 1, total: 4, read: [[80], []], write: [[17], []], read_faster: null, write_faster: null, equal: false, error: null }); },
    compareStop: async () => { store.calls.push("compare stop"); return (store.compare = { ...store.compare!, state: "stopped" }); },
    info: async () => store.builds,
    check: async () => { store.calls.push("engine check"); store.builds = { ...store.builds, llama: { ...store.builds.llama, newest: { tag: "b20000", size: 28e6 }, newer: true } }; return store.builds; },
    update: async (kind: string) => { store.calls.push(`engine update ${kind}`); store.builds = { ...store.builds, job: { kind: "llama", tag: "b20000", state: "testing", done: 28e6, size: 28e6, error: null } }; return store.builds; },
    pick: async (kind: string, build: string | null) => { store.calls.push(`engine pick ${kind} ${build}`); store.builds = { ...store.builds, job: null, llama: { ...store.builds.llama, now: build } }; return store.builds; },
  };
  const images = {
    models: async () => (store.pics ? [{ id: "sd_turbo.gguf", size_bytes: 2e9, status: { value: "unloaded" }, default: true }] : []),
    start: async (b: { prompt: string; n?: number }) => { store.calls.push(`image ${b.prompt} n=${b.n ?? 1}`); store.polls = 0; await store.gate; return { id: "j1" }; },
    job: async () => {
      const ask = { prompt: "x", negative: "", width: 512, height: 512, steps: 1, seed: 42, n: 1, model: "sd_turbo.gguf" };
      if (store.polls < -50) return { id: "j1", status: "cancelled", ask, progress: null, files: [], error: null, seconds: null };
      if (store.mode === "slow" || store.polls++ < 1) return { id: "j1", status: "generating", ask, progress: { stage: "sampling", unit: "steps", completed: 0, total: 1, elapsed_ms: 3000 }, files: [], error: null, seconds: null };
      return { id: "j1", status: "completed", ask, progress: null, files: ["C:\\pics\\fox-42.png"], error: null, seconds: 21 };
    },
    cancel: async () => { store.calls.push("image cancel"); store.mode = "ok"; store.polls = -99; },
    url: async (f: string) => `blob:${f}`,
  };
  const voice = {
    info: async () => ({ on: store.voiceOn, models: store.voiceModel ? [{ file: "ggml-base.en.bin", size: 148e6 }] : [], model: store.voiceModel ? "ggml-base.en.bin" : null, devices: ["Mic A"], max_secs: 120, engine: true }),
    start: async () => { if (store.micBlocked) throw "Windows blocks the microphone. Turn it on in Settings > Privacy & security > Microphone > Let desktop apps access your microphone."; store.calls.push("voice start"); },
    stop: async () => { store.calls.push("voice stop"); return "the meeting moves to Friday"; },
    cancel: async () => { store.calls.push("voice cancel"); },
  };
  const savePicture = async (f: string) => { store.calls.push(`save picture ${f}`); return `C:\\x\\${f}`; };
  const attachFile = async (f: File, ocr = false) => ocr || f.name.endsWith(".pdf") ? store.ocr(f) : (f.type.startsWith("image/") ? { name: f.name, kind: "image", content: `![${f.name}](<C:\\Hey\\attached\\${f.name}>)` } : { name: f.name, kind: "text", content: "File " + f.name + ":\n```\n" + (await f.text()) + "\n```" });
  const appUpdate = {
    info: async () => store.update,
    check: async () => { store.calls.push("app check"); if (store.updateErr) throw store.updateErr; return store.update; },
    install: async () => { store.calls.push("app install"); return (store.update = { ...store.update, state: "downloading", done: 35e6 }); },
  };
  return { stopAttach: async () => { store.calls.push("attach stop"); store.halt(); }, FORMULA_FILES: ["a.onnx", "b.onnx"], formulasReady: async () => store.formulas, searchReady: async () => false, ApiError, appUpdate, db, chatStream, saveFile, savePicture, images, voice, engines, win, onEvent, models, tools, attachFile, prefs, connect: async () => ({}), listModels, engineStatus: async () => ({ port: store.portUser ? 14747 : 4747, wanted_port: 4747, port_user: store.portUser, loaded: store.loaded, loading: [], models_dir: "C:\\m", online: !store.offline, card: store.card, ram: { total_bytes: 2 ** 34, free_bytes: 8e9, models_bytes: 4.9e9 } }) };
});

import App from "./App";
import { dropDraft } from "./components/Composer";
import { byFit, fit, guessTags } from "./components/ModelsPage";
import { pickOffers } from "./components/Onboarding";
import { SUGGESTED } from "./lib/catalog";

beforeEach(() => {
  for (let id = 0; id < 300; id++) dropDraft(id); // unsent text of the test before
  Object.assign(store, { liquid: false, jobs: [], denseSize: 4e9, hfMoe: true, known: true, unsure: false, hidden: false, pages: false, params: 8e9, portUser: null, compare: null, chats: [], msgs: [], nextId: 1, bodies: [], updateErr: null, update: { found: null, state: "", done: 0, error: null }, mode: "ok", saved: null, loaded: ["moe"], label: "main", calls: [], events: {}, names: {}, dense: false, tooBig: false, granite: false, toolsOn: false, webOn: true, toolModel: false, visionModel: false, uncensored: false, toolPlan: [], answer: null, prefs: {}, qwen: false, pics: false, polls: 0, voiceOn: true, voiceModel: true, micBlocked: false, formulas: true, long: false, halt: () => {}, gate: null, ahead: [], offline: false, card: null, restartGate: null, ocr: undefined, builds: { llama: { now: null, bundled: "b13526", fast: true, builds: [], custom: null, newest: null, newer: false }, sd: { now: null, bundled: "master-1282-96eeca1", fast: false, builds: [], custom: null, newest: null, newer: false }, job: null } });
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => setTimeout(() => f(0), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  localStorage.clear();
});
afterEach(cleanup);

async function sendText(text: string) {
  const box = await screen.findByRole("textbox", { name: "Message" });
  await waitFor(() => expect(screen.getByRole("button", { name: "Model" }).textContent).toContain("Test MoE"));
  fireEvent.change(box, { target: { value: text } });
  fireEvent.keyDown(box, { key: "Enter" });
}

describe("unsent text", () => {
  const chat = (id: number, title: string) => ({ id, title, model: "moe", source: "app", system_prompt: null, params: {}, thinking: null, pinned: false, created_at: id, updated_at: id }) as Chat;
  const box = async () => (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
  it("stays with its chat after Settings and another chat, with its files, until it is sent", async () => {
    store.chats.push(chat(91, "One"), chat(92, "Two"));
    store.nextId = 200;
    render(<App />);
    fireEvent.change(await box(), { target: { value: "new chat text" } });
    fireEvent.click(await screen.findByRole("button", { name: "One" }));
    await waitFor(async () => expect((await box()).value).toBe(""));
    fireEvent.change(await box(), { target: { value: "text for one" } });
    const file = new File(["hi"], "notes.txt", { type: "text/plain" });
    fireEvent.change(screen.getByTestId("file-input"), { target: { files: [file] } });
    await screen.findByText(/notes\.txt/);
    fireEvent.click(screen.getByRole("button", { name: "Two" }));
    await waitFor(async () => expect((await box()).value).toBe(""));
    expect(screen.queryByText(/notes\.txt/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    await screen.findByRole("heading", { name: "Settings" });
    fireEvent.click(screen.getByRole("button", { name: "One" }));
    await waitFor(async () => expect((await box()).value).toBe("text for one"));
    expect(screen.getByText(/notes\.txt/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^New chat/ }));
    await waitFor(async () => expect((await box()).value).toBe("new chat text"));
    fireEvent.keyDown(await box(), { key: "Enter" });
    await waitFor(() => expect(store.bodies.length).toBeGreaterThan(0));
    await waitFor(async () => expect((await box()).disabled).toBe(false));
    expect((await box()).value).toBe("");
    fireEvent.click(screen.getByRole("button", { name: /^New chat/ }));
    await waitFor(async () => expect((await box()).value).toBe(""));
  });
});

describe("page preview", () => {
  it("opens the page in a frame that is cut off from Hey", async () => {
    store.chats.push({ id: 91, title: "Page", model: "moe", source: "app", system_prompt: null, params: {}, thinking: null, pinned: false, created_at: 1, updated_at: 1 } as unknown as Chat);
    store.msgs.push({ id: 1, chat_id: 91, seq: 1, role: "assistant", content: "```html\n<b>hi</b>\n```\n```js\nlet a\n```", reasoning: null, stats: null, versions: [], active: 0, created_at: 1 });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Page" }));
    fireEvent.click(await screen.findByRole("button", { name: "Preview" })); // one button: not for the js block
    const frame = await screen.findByTitle("Preview of the page");
    expect(store.calls).toContain("preview <b>hi</b>");
    // Never allow-same-origin: the frame has Tauri's call key, and only the "null" origin stops it.
    expect(frame.getAttribute("sandbox")).toBe("allow-scripts allow-forms");
  });
});

describe("saved roles", () => {
  it("is saved in Chat settings, picked in a new chat and sent; delete asks first", async () => {
    render(<App />);
    const pick = await screen.findByRole("combobox", { name: "Role" });
    fireEvent.change(pick, { target: { value: "new:" } });
    const dialog = await screen.findByRole("dialog", { name: /chat/i });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Instructions/ }), { target: { value: "Translate to English." } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Role name" }), { target: { value: "Translator" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save as role" }));
    await waitFor(() => expect(store.calls).toContain("set role.Translator=Translate to English."));
    cleanup();
    store.prefs = { roles: { Translator: "Translate to English." } };
    render(<App />);
    await screen.findByRole("option", { name: "Translator" });
    fireEvent.change(screen.getByRole("combobox", { name: "Role" }), { target: { value: "role:Translator" } });
    await sendText("Hallo");
    await waitFor(() => expect(JSON.stringify(store.bodies.at(-1))).toContain("Translate to English."));
    await waitFor(() => expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: /^Chat settings/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete role" }));
    expect(store.calls.some((x) => x === "set role.Translator=none")).toBe(false);
    fireEvent.click(within(await screen.findByRole("dialog", { name: /Delete the role/ })).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(store.calls).toContain("set role.Translator=none"));
  });
});

describe("stars and delete all", () => {
  it("a star keeps a chat on top and safe from Delete all, which asks first", async () => {
    const old = (id: number, title: string) => ({ id, title, model: "moe", source: "app", system_prompt: null, params: {}, thinking: null, pinned: false, created_at: id, updated_at: id }) as Chat;
    store.chats.push(old(91, "Keep me"), old(92, "Old one"), old(93, "Old two"));
    render(<App />);
    const menu = async (chat: string) => {
      const b = await screen.findByRole("button", { name: `Actions for ${chat}` });
      await act(async () => { fireEvent.pointerDown(b, { button: 0, ctrlKey: false, pointerType: "mouse" }); });
    };
    await menu("Keep me");
    fireEvent.click(await screen.findByRole("menuitem", { name: "Star" }));
    expect(await screen.findByRole("heading", { name: "Starred" })).toBeTruthy();
    await menu("Keep me");
    fireEvent.keyDown(await screen.findByRole("menuitem", { name: "Remove the star" }), { key: "Escape" });
    fireEvent.click(screen.getByRole("button", { name: "Old two" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete all chats without a star" }));
    const dialog = await screen.findByRole("dialog", { name: "Delete 2 chats?" });
    expect(store.chats).toHaveLength(3);
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete all" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Old one" })).toBeNull());
    expect(store.chats.map((c) => c.title)).toEqual(["Keep me"]);
    expect((screen.getByRole("button", { name: "Delete all chats without a star" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("engine updates, moved folder and clean-up", () => {
  const settings = async (page: string) => {
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    fireEvent.click(await screen.findByRole("button", { name: page }));
  };
  it("chats and pictures have their own graphics card switch", async () => {
    render(<App />);
    await settings("Engine");
    // No dedicated card: the picture switch cannot be used.
    const none = await screen.findByRole("switch", { name: "Use the graphics card for pictures" });
    expect((none as HTMLButtonElement).disabled).toBe(true);
    cleanup();
    store.card = { name: "Quadro M1200", good: true };
    render(<App />);
    await settings("Engine");
    const pics = await screen.findByRole("switch", { name: "Use the graphics card for pictures" });
    await waitFor(() => expect(pics.getAttribute("aria-checked")).toBe("true")); // automatic: a good card
    fireEvent.click(pics);
    await waitFor(() => expect(store.calls).toContain("set gpu_images=false"));
    fireEvent.click(screen.getByRole("switch", { name: "Use the graphics card for chats" }));
    await waitFor(() => expect(store.calls).toContain("set gpu=true"));
  });

  it("compares both engines, shows the run and the result, and can stop", async () => {
    render(<App />);
    await settings("Engine");
    fireEvent.click(await screen.findByRole("button", { name: "Compare engines" }));
    expect(await screen.findByText("Comparing with Ling: round 2 of 4…")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(await screen.findByText("You stopped the comparison.")).toBeTruthy();
    expect(screen.queryByRole("table")).toBeNull(); // only one engine was measured
    fireEvent.click(screen.getByRole("button", { name: "Compare again" }));
    await screen.findByRole("button", { name: "Stop" });
    store.compare = { ...store.compare!, state: "done", done: 4, read: [[82, 84], [64, 64]], write: [[17.7, 17.7], [16.8, 18.1]], read_faster: "hey" };
    expect((await screen.findByRole("row", { name: /llama.cpp b13710/ }, { timeout: 3000 })).textContent).toBe("llama.cpp b1371064.017.5");
    expect(screen.getByText("Reading is 30% faster with the Hey engine. Writing: no clear difference.")).toBeTruthy();
    store.compare = { ...store.compare!, state: "running" };
    fireEvent.click(screen.getByRole("button", { name: "Compare again" }));
    await screen.findByRole("button", { name: "Stop" });
    store.compare = { ...store.compare!, state: "failed", read: [[], []], write: [[], []], error: "This model is too big." };
    expect(await screen.findByText("This model is too big.", {}, { timeout: 3000 })).toBeTruthy();
  });
  it("checks, updates with a test, shows a failed test, and goes back to the Hey engine", async () => {
    render(<App />);
    await settings("Engine");
    expect(((await screen.findByLabelText("Chat engine")) as HTMLSelectElement).selectedOptions[0].text).toBe("Hey engine b13526 (fast reading)");
    expect((screen.getByLabelText("Picture engine") as HTMLSelectElement).selectedOptions[0].text).toMatch(/^Built-in master-/);
    expect(store.calls).not.toContain("engine check"); // never asks GitHub by itself
    fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    fireEvent.click(await screen.findByRole("button", { name: "Download llama.cpp b20000 (28 MB)" }));
    expect(await screen.findByText(/^Testing b20000 with your smallest model/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "Check for updates" }) as HTMLButtonElement).disabled).toBe(true);
    store.builds = { ...store.builds, job: { ...store.builds.job!, state: "failed", error: "It did not start." } };
    expect(await screen.findByText(/b20000 was not installed, the old build stays. It did not start./, {}, { timeout: 3000 })).toBeTruthy();
    store.builds = { ...store.builds, llama: { ...store.builds.llama, builds: ["b20000"] }, job: { ...store.builds.job!, state: "done", error: null } };
    cleanup();
    render(<App />);
    await settings("Engine");
    expect(await screen.findByText(/b20000 passed the test and is in the list now./)).toBeTruthy(); // the Hey engine stays
    cleanup();
    store.builds = { ...store.builds, job: null, llama: { now: "b20001", bundled: "b13526", fast: true, builds: ["b20001", "b20000"], custom: null, newest: { tag: "b20001", size: 28e6 }, newer: false } };
    render(<App />);
    await settings("Engine");
    const pick = (await screen.findByLabelText("Chat engine")) as HTMLSelectElement;
    expect(pick.value).toBe("b20001");
    fireEvent.change(pick, { target: { value: "" } }); // two updates later the Hey engine is still there
    await waitFor(() => expect(store.calls).toContain("engine pick llama null"));
    await waitFor(() => expect(pick.value).toBe(""));
    expect([...pick.options].map((o) => o.text)).toEqual(["Hey engine b13526 (fast reading)", "llama.cpp b20001", "llama.cpp b20000"]);
  });

  it("app update: checks on a click, shows what is new, the progress and an error", async () => {
    render(<App />);
    await settings("About");
    fireEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText("This is the newest version.")).toBeTruthy();
    store.updateErr = "Cannot reach GitHub: offline";
    fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Cannot reach GitHub");
    await waitFor(() => expect(screen.queryByText("This is the newest version.")).toBeNull());
    store.updateErr = null;
    store.update = { ...store.update, found: { version: "0.2.0", notes: "Faster start", size: 70e6 } };
    fireEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    const go = await screen.findByRole("button", { name: "Update to 0.2.0 (70 MB)" });
    expect(screen.getByText("Faster start")).toBeTruthy();
    expect(store.calls).not.toContain("app install"); // only after a click
    fireEvent.click(go);
    expect(await screen.findByText("Downloading 0.2.0: 50%")).toBeTruthy();
    expect((go as HTMLButtonElement).disabled).toBe(true);
    store.update = { ...store.update, state: "", error: "The file is damaged." };
    expect(await screen.findByText("The file is damaged.", {}, { timeout: 3000 })).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Look for a new version" }));
    await waitFor(() => expect(store.calls).toContain("set update_check=false"));
  });

  it("chat backups: the last one, another folder with its error, the default again, and off", async () => {
    render(<App />);
    await settings("About");
    expect(await screen.findByText(/^Last backup: /)).toBeTruthy();
    expect(screen.getByText("C:\\d\\backups")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Use default" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Choose folder" }));
    expect((await screen.findByRole("alert")).textContent).toContain("The folder was not found.");
    expect(store.calls).toContain("set backup_dir=D:\\LLMTest\\models");
    expect(screen.getByText("No backup yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Use default" }));
    expect(await screen.findByText(/^Last backup: /)).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Automatic backups" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Choose folder" })).toBeNull());
    expect(store.calls).toContain("set chat_backup=false");
  });

  it("restore: a list, a question first, and a bad file shows why", async () => {
    render(<App />);
    await settings("About");
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    const d = await screen.findByRole("dialog", { name: "Restore a backup" });
    expect(await within(d).findByText(/chats and settings/)).toBeTruthy();
    expect(within(d).getByText(/chats only/)).toBeTruthy();
    fireEvent.click(within(d).getByRole("button", { name: "Choose a file…" }));
    let q = await screen.findByRole("dialog", { name: "Restore hey-2026-11-01.db?" });
    expect(store.calls.some((c) => c.startsWith("restore"))).toBe(false);
    fireEvent.click(within(q).getByRole("button", { name: "Restore" }));
    expect((await screen.findByRole("alert")).textContent).toContain("not a Hey backup");
    fireEvent.click(screen.getAllByRole("button", { name: /^Restore the backup of/ })[0]);
    q = await screen.findByRole("dialog", { name: /^Restore the backup of/ });
    fireEvent.click(within(q).getByRole("button", { name: "Restore" }));
    await waitFor(() => expect(store.calls).toContain("restore C:\\d\\backups\\hey-2027-01-01.db"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("temporary files show their size and are deleted after a question", async () => {
    render(<App />);
    await settings("About");
    await screen.findByText("1.4 GB");
    fireEvent.click(screen.getByRole("button", { name: "Delete now" }));
    expect(store.calls).not.toContain("delete read texts");
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    await waitFor(() => expect(store.calls).toContain("delete read texts"));
    await screen.findByText("0 MB");
    expect((screen.getByRole("button", { name: "Delete now" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("a moved Hey folder shows one Fix button", async () => {
    store.prefs = { system: { stale: ["path", "login"] } };
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Fix it" }));
    await waitFor(() => expect(store.calls).toContain("system fix"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Fix it" })).toBeNull());
  });

  it("clean-up asks, and deletes chats only with the tick", async () => {
    render(<App />);
    await settings("About");
    const open = async () => fireEvent.click(await screen.findByRole("button", { name: "Clean up…" }));
    await open();
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(store.calls.some((c) => c.startsWith("cleanup"))).toBe(false);
    await open();
    fireEvent.click(await screen.findByRole("button", { name: "Clean up and quit" }));
    await waitFor(() => expect(store.calls).toContain("cleanup false"));
    await open();
    fireEvent.click(await screen.findByRole("checkbox", { name: /delete my chats/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Clean up and quit" }));
    await waitFor(() => expect(store.calls).toContain("cleanup true"));
  });
});

describe("voice input", () => {
  const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
  it("records, shows time and level, and Enter puts the text at the cursor without sending", async () => {
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box(), { target: { value: "Write to my team:" } });
    fireEvent.click(await screen.findByRole("button", { name: "Speak your message" }));
    await waitFor(() => expect(store.calls).toContain("voice start"));
    await act(async () => store.events["hey://voice-level"]({ level: 0.5, secs: 7.2 }));
    expect(screen.getByTestId("mic-time").textContent).toBe("0:07");
    expect((screen.getByLabelText("Microphone level").firstChild as HTMLElement).style.width).toBe("50%");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(box().value).toBe("Write to my team: the meeting moves to Friday"));
    expect(store.bodies).toHaveLength(0);
    expect(store.msgs).toHaveLength(0);
  });

  it("Esc cancels with no text; Ctrl+Shift+Space does nothing; a blocked mic shows the clear message", async () => {
    render(<App />);
    const micBtn = await screen.findByRole("button", { name: "Speak your message" });
    fireEvent.keyDown(box(), { key: " ", code: "Space", ctrlKey: true, shiftKey: true });
    await new Promise((r) => setTimeout(r, 50));
    expect(store.calls).not.toContain("voice start");
    fireEvent.click(micBtn);
    await waitFor(() => expect(store.calls).toContain("voice start"));
    await screen.findByRole("button", { name: "Stop recording (Enter)" });
    fireEvent.keyDown(box(), { key: "Escape" });
    await waitFor(() => expect(store.calls).toContain("voice cancel"));
    expect(box().value).toBe("");
    expect(store.calls).not.toContain("voice stop");
    store.micBlocked = true;
    fireEvent.click(screen.getByRole("button", { name: "Speak your message" }));
    expect(await screen.findByText(/^Windows blocks the microphone/)).toBeTruthy();
  });

  it("with no voice model the mic opens Settings > Voice, which downloads one and saves the voice settings", async () => {
    store.voiceModel = false;
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Download a voice model to speak your message" }));
    const dl = await screen.findAllByRole("button", { name: "Download" });
    fireEvent.click(dl[0]);
    await waitFor(() => expect(store.calls).toContain("download ggerganov/whisper.cpp ggml-base.en.bin - voice"));
    fireEvent.change(screen.getByRole("combobox", { name: "Microphone" }), { target: { value: "Mic A" } });
    const f = screen.getByRole("textbox", { name: "Longest recording" });
    fireEvent.change(f, { target: { value: "30" } });
    fireEvent.blur(f);
    fireEvent.click(screen.getByRole("switch", { name: "Voice input" }));
    await waitFor(() => expect(store.calls.filter((c) => c.startsWith("set "))).toEqual(["set voice_device=Mic A", "set voice_max_secs=30", "set voice=false"]));
  });

  it("voice off hides the mic button", async () => {
    store.voiceOn = false;
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByRole("button", { name: /Speak your message|voice model/ })).toBeNull();
  });
});

describe("pictures", () => {
  it("the card shows while the model still writes the call", async () => {
    Object.assign(store, { toolModel: true, pics: true, toolPlan: ["generate_image"], mode: "writes" });
    render(<App />);
    await sendText("make me a picture of a fox");
    expect((await screen.findByTestId("picture-progress")).textContent).toBe("Getting ready");
    expect(screen.getByRole("status", { name: "Making a picture" }).textContent).toContain("a red fox");
    expect(store.calls).not.toContain("image a red fox n=1");
    expect(await screen.findByText("Answer number 2", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.queryByTestId("picture-progress")).toBeNull();
  });

  it("a tools model calls generate_image: a progress card, then the picture is shown, stored and hidden from the model", async () => {
    Object.assign(store, { toolModel: true, pics: true, toolPlan: ["generate_image"] });
    render(<App />);
    await sendText("make me a picture of a fox");
    expect((await screen.findByTestId("picture-progress")).textContent).toBe("Drawing · step 0 of 1 · 3 s");
    expect(await screen.findByText("Answer number 2", {}, { timeout: 3000 })).toBeTruthy();
    const first = store.bodies[0] as { tools: { function: { name: string } }[]; messages: { content: string }[] };
    expect(first.tools.map((t) => t.function.name)).toEqual(["web_search", "generate_image"]);
    expect(first.messages[0].content).toContain("generate_image tool");
    expect(store.calls).toContain("image a red fox n=1");
    const saved = store.msgs.find((m) => m.role === "assistant")!;
    expect(saved.content).toBe("![a red fox](hey-image:fox-42.png)\n\nAnswer number 2");
    expect(saved.stats).toMatchObject({ images: [{ prompt: "x", seed: 42, size: "512x512", seconds: 21 }] });
    expect(((await screen.findByRole("img", { name: "a red fox" })) as HTMLImageElement).src).toBe("blob:fox-42.png");
    // The next question sends the picture as text, not as a link to copy.
    await sendText("thanks");
    await waitFor(() => expect(store.bodies.length).toBe(3));
    // The tool call and its result go along, so the model sees that a tool made it.
    const third = store.bodies[2] as { messages: { role: string; content: string; tool_calls?: unknown[] }[] };
    expect(third.messages.map((m) => m.role)).toEqual(["system", "user", "assistant", "user", "assistant", "tool", "assistant", "user"]);
    expect(third.messages[4].tool_calls).toHaveLength(1);
    expect(third.messages[6].content).toBe("[picture made by Hey: a red fox]\n\nAnswer number 2");
    await waitFor(() => expect(store.msgs).toHaveLength(4), { timeout: 3000 }); // else it goes on into the next test
  });

  it("Stop ends a command that runs, and the message box is on again without an error", async () => {
    Object.assign(store, { toolsOn: true, toolModel: true, toolPlan: ["run_shell"], long: true });
    render(<App />);
    await sendText("run it");
    const run = await screen.findByRole("button", { name: "Run" });
    expect(screen.queryByText("Running run_shell…")).toBeNull(); // Hey waits for the user
    fireEvent.click(run);
    expect((await screen.findByText("Running run_shell…")).closest("[role=status]")!.querySelector(".animate-spin")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Stop (Esc)" }));
    await waitFor(() => expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false));
    expect(store.calls.some((c) => /^tool stop [1-9]/.test(c))).toBe(true);
    expect(store.bodies).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Stop before the picture job has started still cancels it", async () => {
    let started = () => {};
    Object.assign(store, { pics: true, mode: "slow", gate: new Promise<void>((r) => { started = r; }) });
    render(<App />);
    await sendText("/image a fox");
    fireEvent.click(await screen.findByRole("button", { name: "Stop (Esc)" }));
    expect(store.calls).not.toContain("image cancel");
    started();
    await waitFor(() => expect(store.calls).toContain("image cancel"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop (Esc)" })).toBeNull());
  });

  it("/image makes a picture without the chat model; Cancel stops it; Save as and variations work", async () => {
    Object.assign(store, { pics: true, mode: "slow" });
    render(<App />);
    await sendText("/image a lighthouse at night");
    const card = await screen.findByRole("status", { name: "Making a picture" });
    fireEvent.click(within(card).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(store.calls).toContain("image cancel"));
    await waitFor(() => expect(screen.queryByRole("status", { name: "Making a picture" })).toBeNull());
    expect(store.msgs.filter((m) => m.role === "assistant")).toHaveLength(0);
    await sendText("/image a lighthouse at night");
    expect(await screen.findByRole("img", { name: "a lighthouse at night" }, { timeout: 3000 })).toBeTruthy();
    expect(store.bodies).toHaveLength(0);
    expect(store.chats[0].title).toBe("a lighthouse at night");
    fireEvent.click(screen.getByRole("button", { name: "Save as" }));
    await waitFor(() => expect(store.calls).toContain("save picture fox-42.png"));
    fireEvent.click(screen.getByRole("button", { name: "Make variations (2 new pictures)" }));
    await waitFor(() => expect(store.calls).toContain("image a lighthouse at night n=2"));
    await waitFor(() => expect(store.msgs.filter((m) => m.role === "assistant")).toHaveLength(2));
    // Regenerate on a /image answer makes a new picture, not a chat answer.
    await waitFor(() => expect(screen.getAllByRole("img", { name: "a lighthouse at night" })).toHaveLength(2)); // same fake file twice
    expect(screen.getByTestId("picture-from").textContent).toBe(" Variations of: a lighthouse at night");
    expect(store.msgs.at(-1)!.stats).toMatchObject({ picture_from: "Variations of: a lighthouse at night" });
    await waitFor(() => expect(screen.queryByRole("status", { name: "Making a picture" })).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Regenerate" }));
    await waitFor(() => expect(store.msgs.filter((m) => m.role === "assistant")).toHaveLength(3), { timeout: 3000 });
    expect(store.msgs.at(-1)!.stats).toMatchObject({ picture_from: "Again: a lighthouse at night" });
    expect(store.bodies).toHaveLength(0);
    // Markdown export links the file in the pictures folder.
    const trigger = screen.getByRole("button", { name: "Chat actions" });
    await act(async () => { fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: "mouse" }); });
    fireEvent.click(await screen.findByRole("menuitem", { name: /Export as Markdown/ }));
    await waitFor(() => expect(store.saved?.text).toContain("![a lighthouse at night](<file:///C:/pics/fox-42.png>)"));
  });

  it("a tool the request did not offer never runs", async () => {
    Object.assign(store, { toolModel: true, pics: true, webOn: true, toolPlan: ["list_dir"] });
    render(<App />);
    await sendText("list my files");
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.calls.some((c) => c.startsWith("tool "))).toBe(false);
    const second = store.bodies[1] as { messages: { role: string; content: string }[] };
    expect(second.messages.at(-1)).toMatchObject({ role: "tool", content: "The tool list_dir is not available in this chat." });
  });

  it("a model without tools: a draw request becomes the prompt", async () => {
    Object.assign(store, { pics: true });
    render(<App />);
    await sendText("Draw a cat on a sofa");
    expect(await screen.findByText(/This model cannot use tools/, {}, { timeout: 3000 })).toBeTruthy();
    expect(store.calls).toContain("image Draw a cat on a sofa n=1");
    expect(store.bodies).toHaveLength(0);
  });
});

describe("tray events", () => {
  it("Settings opens the Settings page; New chat goes back to the chat", async () => {
    render(<App />);
    await screen.findByText("What can I help with?");
    act(() => store.events["hey://settings"](undefined));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    act(() => store.events["hey://new-chat"](undefined));
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
  });
});

describe("desktop tools", () => {
  it("the Tools switch is saved, tools run in a loop, and the steps are shown and stored", async () => {
    Object.assign(store, { toolModel: true, toolPlan: ["list_dir"] });
    render(<App />);
    const sw = await screen.findByRole("button", { name: "Tools off" });
    await waitFor(() => expect(sw.hasAttribute("disabled")).toBe(false));
    fireEvent.click(sw);
    expect(store.calls).toContain("tools true");
    expect(screen.getByRole("button", { name: /^Tools on/ }).getAttribute("aria-pressed")).toBe("true");
    await sendText("list my files");
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.calls).toContain('tool list_dir {"path": "."}');
    const [first, second] = store.bodies as { tools?: unknown; messages: { role: string; content: string; tool_calls?: { id: string }[]; tool_call_id?: string }[] }[];
    expect(first.tools).toBeTruthy();
    expect(first.messages[0].content).toMatch(/^You are Hey[^\n]*\n\nTOOL NOTE$/);
    expect(first.messages[0].content).not.toContain("no internet");
    expect(second.messages.slice(-2)).toMatchObject([{ role: "assistant", tool_calls: [{ id: "c0" }] }, { role: "tool", tool_call_id: "c0", content: "a.txt" }]);
    expect(screen.getByRole("list", { name: "Tool steps" }).textContent).toMatch(/^· list_dir \.7 ms$/); // each step shows its time
    expect(store.msgs.find((m) => m.role === "assistant")!.stats).toMatchObject({ tool_steps: 1, tools: [expect.stringMatching(/^list_dir \. · 7 ms$/)] });
  });

  it("safety net: the model says it cannot search while web search is on, so Hey searches itself", async () => {
    Object.assign(store, { toolModel: true, mode: "denies" });
    render(<App />);
    await sendText("tell me  about imran khan");
    expect(await screen.findByText("Answer number 3")).toBeTruthy();
    expect(store.calls).toContain('tool web_search {"query":"tell me about imran khan"} web-only');
    expect(store.calls.filter((c) => c.includes("to the end"))).toEqual([]); // Hey left after the first sentence
    const [first, forced, second] = store.bodies as { tools: unknown; tool_choice?: unknown; messages: { role: string; content: string }[] }[];
    expect(forced).toEqual({ ...first, tool_choice: { type: "function", function: { name: "web_search" } } }); // nothing to read again
    expect(second.tool_choice).toBeUndefined();
    expect(second.messages[0]).toEqual(first.messages[0]);
    expect(second.messages.slice(-2)).toMatchObject([{ role: "assistant", content: "", tool_calls: [{ id: "call_0", function: { name: "web_search" } }] }, { role: "tool", tool_call_id: "call_0" }]);
    const saved = store.msgs.find((m) => m.role === "assistant")!;
    expect(saved.content).toBe("Answer number 3");
    expect(saved.stats).toMatchObject({ tool_steps: 1 });
    // The model searches when it must: its own words are used.
    cleanup();
    Object.assign(store, { toolPlan: ["web_search"], chats: [], msgs: [], calls: [], bodies: [] });
    render(<App />);
    await sendText("tell me about imran khan");
    expect(await screen.findByText("Answer number 3")).toBeTruthy();
    expect(store.calls.filter((c) => c.startsWith("tool "))).toEqual(['tool web_search {"query":"Imran Khan biography"} web-only']);
    // Web search off: the sentence is true, so it stays.
    cleanup();
    Object.assign(store, { webOn: false, toolPlan: [], chats: [], msgs: [], calls: [], bodies: [] });
    render(<App />);
    await sendText("tell me about imran khan");
    expect(await screen.findByText(/He is a politician\./)).toBeTruthy();
    expect(store.calls.filter((c) => c.startsWith("tool "))).toEqual([]);
  });

  it("quick web answer after one search; Look deeper opens a page and keeps the quick answer", async () => {
    Object.assign(store, { toolModel: true, pages: true, toolPlan: ["web_search"] });
    render(<App />);
    await sendText("news today");
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    type B = { tool_choice?: { function: { name: string } }; messages: { role: string; content: string }[] };
    const quickBody = store.bodies[1] as B;
    expect(quickBody.messages.slice(-3).map((m) => m.role)).toEqual(["tool", "assistant", "user"]);
    expect(quickBody.messages.at(-1)!.content).toMatch(/^Answer my question now/);
    expect(quickBody.tool_choice).toBeUndefined();
    expect(store.msgs.at(-1)!.stats).toMatchObject({ quick: true, tool_steps: 1 });
    store.toolPlan = ["web_fetch"];
    fireEvent.click(await screen.findByRole("button", { name: "Look deeper" }));
    expect(await screen.findByText("Answer number 4")).toBeTruthy();
    const deep = store.bodies[2] as B;
    expect(deep.tool_choice!.function.name).toBe("web_fetch");
    // Nothing to read again: the same messages, then the quick answer and the new request.
    expect(deep.messages.slice(0, -2)).toEqual(quickBody.messages);
    expect(deep.messages.slice(-2)).toMatchObject([{ role: "assistant", content: "Answer number 2" }, { role: "user" }]);
    const m = store.msgs.at(-1)!;
    // One answer in the order it came; the quick one is no own version any more.
    expect(m.versions.map((v) => v.content)).toEqual(["Answer number 4"]);
    expect(m.stats).toMatchObject({ tools: [expect.stringMatching(/^web_search \. · 7 ms$/), expect.stringMatching(/^web_fetch \. · 7 ms$/)], flow: [{ tool: expect.stringMatching(/^web_search \. · 7 ms$/) }, { text: "Answer number 2" }, { tool: expect.stringMatching(/^web_fetch \. · 7 ms$/) }] });
    expect(screen.getAllByTestId("msg-assistant").at(-1)!.textContent).toMatch(/web_search.*Answer number 2.*web_fetch.*Answer number 4/s);
    expect(m.stats!.quick).toBeUndefined();
    expect(screen.queryByRole("button", { name: "Look deeper" })).toBeNull();
    // The next question goes on after all of it.
    await sendText("thanks");
    await screen.findByText("Answer number 5");
    expect((store.bodies[4] as B).messages.slice(0, (store.bodies[3] as B).messages.length)).toEqual((store.bodies[3] as B).messages);
  });

  it("Look deeper that fails keeps the quick answer", async () => {
    Object.assign(store, { toolModel: true, pages: true, toolPlan: ["web_search"] });
    render(<App />);
    await sendText("news today");
    const b = await screen.findByRole("button", { name: "Look deeper" });
    Object.assign(store, { toolPlan: ["web_fetch"], mode: "ram" });
    fireEvent.click(b);
    expect((await screen.findByRole("alert")).textContent).toMatch(/free RAM/);
    expect(store.msgs.at(-1)).toMatchObject({ content: "Answer number 2", stats: { quick: true }, versions: [{ content: "Answer number 2" }] });
    expect(screen.getAllByText("Answer number 2")).toHaveLength(1);
  });

  it("text before a tool stays above its step, for any tool; Continue keeps both", async () => {
    Object.assign(store, { mode: "says", toolModel: true, toolsOn: true, toolPlan: ["list_dir", "read_file"] });
    render(<App />);
    await sendText("list");
    await screen.findByText("Answer number 2");
    await waitFor(() => expect(store.msgs).toHaveLength(2));
    const flow = [{ text: "I look first." }, { tool: expect.stringMatching(/^list_dir \. · 7 ms$/) }, { tool: "read_file: not offered" }];
    const m = store.msgs.at(-1)!;
    expect(m).toMatchObject({ content: "Answer number 2", stats: { flow } });
    m.stats!.finish = "length";
    cleanup();
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "list" }));
    fireEvent.click(await screen.findByRole("button", { name: "Continue the answer" }));
    await waitFor(() => expect(store.msgs.at(-1)!.content).toBe("Answer number 2Answer number 3"));
    expect(store.msgs.at(-1)!.stats!.flow).toEqual(flow);
    await waitFor(() => expect(screen.getByTestId("msg-assistant").textContent).toMatch(/I look first\..*list_dir.*read_file.*Answer number 2/s));
  });

  it("no quick answer after a pasted link, with a file in the chat, or with the wrench on", async () => {
    const own = () => store.bodies.some((b) => JSON.stringify(b).includes("Answer my question now"));
    for (const [plan, wrench, q] of [["web_fetch", false, "what is on https://example.com"], ["web_search", true, "news today"], ["web_search", false, "File a.txt:\n```\nold\n```\n\nis this still right?"]] as const) {
      Object.assign(store, { toolModel: true, pages: true, toolsOn: wrench, toolPlan: [plan], chats: [], msgs: [], bodies: [], calls: [] });
      render(<App />);
      await sendText(q);
      expect(await screen.findByText("Answer number 2")).toBeTruthy();
      expect(store.calls.some((c) => c.startsWith(`tool ${plan}`))).toBe(true);
      expect(own()).toBe(false);
      expect(screen.queryByRole("button", { name: "Look deeper" })).toBeNull();
      cleanup();
    }
  });

  it("a short answer that asks to search leads to the search at once, without a slow warning below it", async () => {
    Object.assign(store, { toolModel: true, mode: "offers" });
    render(<App />);
    await sendText("tell me about imran khan");
    expect(await screen.findByText("Answer number 3")).toBeTruthy();
    expect(store.calls).toContain('tool web_search {"query":"tell me about imran khan"} web-only');
    expect(store.msgs.at(-1)!.content).toBe("Answer number 3");
    expect(screen.queryByText(/not a MoE/)).toBeNull();
  });

  it("a shell command shows a Run card; Run runs it, Stop answers no", async () => {
    Object.assign(store, { toolModel: true, toolsOn: true, toolPlan: ["run_shell"] });
    render(<App />);
    await sendText("run dir");
    const card = await screen.findByRole("alertdialog", { name: "Tool question" });
    expect(card.textContent).toContain("PowerShell command:");
    fireEvent.click(within(card).getByRole("button", { name: "Run" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.calls).toContain("answer 7 yes");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    // A second question, stopped: the card goes, the tool gets "no", nothing more is sent.
    await sendText("run dir again");
    await screen.findByRole("alertdialog", { name: "Tool question" });
    fireEvent.click(screen.getByRole("button", { name: "Stop (Esc)" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(store.calls.filter((c) => c === "answer 7 no")).toHaveLength(1);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop (Esc)" })).toBeNull());
    expect(store.bodies).toHaveLength(3);
  });

  it("web search works with the wrench off; the globe button turns it off", async () => {
    Object.assign(store, { toolModel: true, toolPlan: ["web_search"] });
    render(<App />);
    await sendText("news today");
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    const first = store.bodies[0] as { tools: { function: { name: string } }[]; messages: { content: string }[] };
    expect(first.tools.map((t) => t.function.name)).toEqual(["web_search"]);
    expect(first.messages[0].content).toMatch(/^You are Hey.*\n\nWEB NOTE$/);
    expect(store.calls).toContain('tool web_search {"path": "."} web-only');
    fireEvent.click(screen.getByRole("button", { name: /^Web search on/ }));
    expect(store.calls).toContain("web false");
    await sendText("hi");
    await screen.findByText("Answer number 3");
    expect(store.bodies[2].tools).toBeUndefined();
  });

  it("without the switch, or with a model without tools, no tools are sent", async () => {
    Object.assign(store, { toolModel: false, visionModel: false, toolsOn: true, toolPlan: ["list_dir"] });
    render(<App />);
    expect((await screen.findByRole("button", { name: "This model cannot use tools" })).hasAttribute("disabled")).toBe(true);
    await sendText("hi");
    await screen.findByText("Answer number 1");
    expect(store.bodies[0].tools).toBeUndefined();
  });

  it("with both switches off, no tools are sent even when a picture model is installed", async () => {
    Object.assign(store, { toolModel: true, pics: true, webOn: false, toolsOn: false });
    render(<App />);
    await sendText("hi");
    await screen.findByText("Answer number 1");
    expect(store.bodies[0].tools).toBeUndefined();
    expect((store.bodies[0].messages as { role: string; content: string }[])[0].content).not.toContain("generate_image");
  });

  it("an uncensored model starts bare, and the globe opts in without changing the global setting", async () => {
    Object.assign(store, { toolModel: true, pics: true, uncensored: true, webOn: true, toolsOn: false });
    render(<App />);
    const globe = await screen.findByRole("button", { name: /^Web search off/ });
    expect(globe.getAttribute("aria-pressed")).toBe("false");
    await sendText("hi");
    await screen.findByText("Answer number 1");
    expect(store.bodies[0].tools).toBeUndefined();
    fireEvent.click(globe);
    expect(store.calls).not.toContain("web true");
    await sendText("news today");
    await screen.findByText("Answer number 2");
    expect((store.bodies[1].tools as { function: { name: string } }[]).map((t) => t.function.name)).toEqual(["web_search", "generate_image"]);
  });
});

describe("attachments", () => {
  const pick = (files: File[]) => fireEvent.change(screen.getByTestId("file-input"), { target: { files } });

  it("a file goes into the question as text and shows as a chip", async () => {
    render(<App />);
    await sendText("");
    pick([new File(["a,b\n1,2"], "data.csv")]);
    await screen.findByRole("button", { name: "Remove data.csv" });
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "sum up" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByText("Answer number 1");
    const sent = (store.bodies[0] as { messages: { content: string }[] }).messages.at(-1)!.content;
    expect(sent).toBe("File data.csv:\n```\na,b\n1,2\n```\n\nsum up");
    const bubble = screen.getByTestId("msg-user");
    expect(within(bubble).getByRole("list", { name: "Attached files" }).textContent).toBe("data.csv");
    expect(bubble.textContent).not.toContain("a,b");
    expect(screen.queryByRole("button", { name: "Remove data.csv" })).toBeNull();
  });

  it("files without a question: Hey asks to explain them, and the bubble shows it", async () => {
    render(<App />);
    await sendText("");
    const last = () => (store.bodies.at(-1) as { messages: { content: string }[] }).messages.at(-1)!.content;
    pick([new File(["a,b"], "data.csv")]);
    await screen.findByRole("button", { name: "Remove data.csv" });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), { key: "Enter" });
    await screen.findByText("Answer number 1");
    expect(last()).toBe("File data.csv:\n```\na,b\n```\n\nExplain this file in simple words: what it is, and what its main points mean.");
    expect(screen.getByTestId("msg-user").textContent).toContain("Explain this file in simple words");
    await waitFor(() => expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false));
    pick([new File(["x"], "a.txt"), new File(["y"], "b.txt")]);
    await screen.findByRole("button", { name: "Remove b.txt" });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), { key: "Enter" });
    await screen.findByText("Answer number 2");
    expect(last()).toMatch(/Explain these files in simple words/);
  });

  it("a model that cannot see gets the text in the image; Send waits for it; the text can be opened", async () => {
    let done!: () => void;
    const wait = new Promise<void>((r) => { done = r; });
    store.ocr = async (f: File) => { await wait; return { name: f.name, kind: "text", ocr: "Total\t26.55", content: `File ${f.name} (text read from this image):\n\`\`\`\nTotal\t26.55\n\`\`\`` }; };
    render(<App />);
    await sendText("");
    expect(screen.getByRole("button", { name: /^Attach images: this model gets the text/ })).toHaveProperty("disabled", false);
    pick([new File(["x"], "bill.jpg", { type: "image/jpeg" })]);
    await screen.findByText("Reading the file…");
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "What is the total?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(store.bodies).toHaveLength(0);
    done();
    fireEvent.click(await screen.findByRole("button", { name: "Text read from the image" }));
    expect((await screen.findByRole("dialog", { name: "bill.jpg" })).textContent).toContain("Total\t26.55");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), { key: "Enter" });
    await screen.findByText("Answer number 1");
    const sent = (store.bodies[0] as { messages: { content: string }[] }).messages.at(-1)!.content;
    expect(sent).toBe("File bill.jpg (text read from this image):\n```\nTotal\t26.55\n```\n\nWhat is the total?");
    expect(within(screen.getByTestId("msg-user")).getByRole("list", { name: "Attached files" }).textContent).toBe("bill.jpg (text read from this image)");
  });

  it("search by meaning: one download in Settings > Models", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    fireEvent.click(within(await screen.findByRole("navigation", { name: "Settings pages" })).getByRole("button", { name: "Models" }));
    const row = (await screen.findByText("Search by meaning")).closest("div")!.parentElement!;
    fireEvent.click(await waitFor(() => { const b = within(row).getByRole("button", { name: "Download" }) as HTMLButtonElement; expect(b.disabled).toBe(false); return b; }));
    await waitFor(() => expect(store.calls.filter((c) => c.endsWith(" search"))).toHaveLength(1));
  });

  it("maths in a picture: offers the formula reader when it is missing, and shows formulas as maths", async () => {
    store.formulas = false;
    store.ocr = async (f: File) => ({ name: f.name, kind: "text", ocr: "Solve\n$$4^{x}+8=0$$", content: "x" });
    render(<App />);
    await sendText("");
    pick([new File(["x"], "algebra.png", { type: "image/png" })]);
    fireEvent.click(await screen.findByRole("button", { name: "Text read from the image" }));
    expect((await screen.findByRole("dialog", { name: "algebra.png" })).querySelector(".katex")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    fireEvent.click(await screen.findByRole("button", { name: "Get the formula reader" }));
    const row = (await screen.findByText("Read formulas in pictures")).closest("div")!.parentElement!;
    const get = within(row).getByRole("button", { name: "Download" });
    await waitFor(() => expect(get).toHaveProperty("disabled", false));
    fireEvent.click(get);
    await waitFor(() => expect(store.calls.filter((c) => c.endsWith(" formula"))).toHaveLength(2));
  });

  it("a scanned PDF shows the page it reads; Stop keeps the pages so far and says so", async () => {
    store.ocr = async () => {
      store.events["hey://attach-page"]({ page: 2, pages: 12 });
      await new Promise<void>((r) => { store.halt = r; });
      return { name: "exam.pdf", kind: "text", content: "File exam.pdf (text read from the scanned pages 1 to 2 of 12):\n```\nPage 1:\nQ1\n```", ocr: "Page 1:\nQ1", note: "exam.pdf: only the first 2 of 12 pages were read." };
    };
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(document.querySelector("input[type=file]")!, { target: { files: [new File(["x"], "exam.pdf", { type: "application/pdf" })] } });
    expect((await screen.findByText(/Reading page 2 of 12/)).textContent).toContain("Stop and use the pages so far");
    // Another page and back: the line and Stop are still there.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    await waitFor(() => expect(screen.queryByText(/Reading page/)).toBeNull());
    act(() => store.events["hey://new-chat"](null));
    expect(await screen.findByText(/Reading page 2 of 12/)).toBeTruthy();
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "solve" } });
    expect((screen.getByRole("button", { name: /^Send/ }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Stop and use the pages so far" }));
    expect(await screen.findByText("exam.pdf: only the first 2 of 12 pages were read.")).toBeTruthy();
    expect(store.calls).toContain("attach stop");
    expect(screen.queryByText(/Reading page/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Text read from the pages" }));
    expect((await screen.findByRole("dialog")).textContent).toContain("Q1");
    expect((screen.getByRole("textbox", { name: "Message", hidden: true }) as HTMLTextAreaElement).value).toBe("solve");
  });

  it("an image with no text gives a message and no attachment", async () => {
    store.ocr = async () => { throw "cat.png: No text found. To ask about the picture itself, pick a vision model on the Models page."; };
    render(<App />);
    await sendText("");
    pick([new File(["x"], "cat.png", { type: "image/png" })]);
    await screen.findByText(/No text found/);
    expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull();
    expect(screen.queryByText("Reading the file…")).toBeNull();
  });

  it("a vision model gets the photo link and the question", async () => {
    store.visionModel = true;
    render(<App />);
    expect((await screen.findByRole("button", { name: "Attach images" })).hasAttribute("disabled")).toBe(false);
    pick([new File(["x"], "cat.png", { type: "image/png" })]);
    await screen.findByRole("button", { name: "Remove cat.png" });
    await sendText("what is this?");
    await screen.findByText("Answer number 1");
    const sent = (store.bodies[0] as { messages: { content: string }[] }).messages.at(-1)!.content;
    expect(sent).toBe("![cat.png](<C:\\Hey\\attached\\cat.png>)\n\nwhat is this?");
  });

  it("warns before sending an attachment that does not fit the context", async () => {
    render(<App />);
    await sendText("");
    pick([new File(["x".repeat(140000)], "big.txt")]);
    await screen.findByRole("button", { name: "Remove big.txt" });
    fireEvent.click(screen.getByRole("button", { name: "Send (Enter)" }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/about 35\.0k tokens, but only 32\.8k of 32\.8k are free/);
    expect(store.bodies).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Send anyway" }));
    await screen.findByText("Answer number 1");
    expect(store.bodies).toHaveLength(1);
  });
});

describe("settings pages (PLAN 8.4)", () => {
  const open = async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    await screen.findByRole("navigation", { name: "Settings pages" });
  };
  const page = (name: string) => fireEvent.click(within(screen.getByRole("navigation", { name: "Settings pages" })).getByRole("button", { name }));

  it("switches save and undo; the system switches go to the registry calls", async () => {
    await open();
    const sw = (name: string) => screen.getByRole("switch", { name });
    fireEvent.click(sw("Ask before deleting a chat or message"));
    await waitFor(() => expect(sw("Ask before deleting a chat or message").getAttribute("aria-checked")).toBe("false"));
    fireEvent.click(sw("Ask before deleting a chat or message"));
    await waitFor(() => expect(sw("Ask before deleting a chat or message").getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(sw("Start Hey at login"));
    await waitFor(() => expect(sw("Start Hey at login").getAttribute("aria-checked")).toBe("true"));
    page("CLI");
    fireEvent.click(sw("Add hey to PATH"));
    await waitFor(() => expect(sw("Add hey to PATH").getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(sw("Add hey to PATH"));
    await waitFor(() => expect(sw("Add hey to PATH").getAttribute("aria-checked")).toBe("false"));
    page("API");
    fireEvent.click(sw("Keep the API on"));
    await waitFor(() => expect(sw("Keep the API on").getAttribute("aria-checked")).toBe("true"));
    expect(store.calls).toEqual(["set confirm_delete=false", "set confirm_delete=true", "system login=true", "system path=true", "system path=false", "system background=true"]);
  });

  it("the Tools page has what the app and the CLI share: web search, its keys and tool trust", async () => {
    await open();
    page("Tools");
    fireEvent.click(screen.getByRole("switch", { name: "Web search without tools" }));
    fireEvent.change(screen.getByRole("combobox", { name: "Trust run_shell" }), { target: { value: "deny" } });
    await waitFor(() => expect(store.calls).toEqual(["set web_tools=true", "set tool_trust.run_shell=deny"]));
    expect(screen.getByLabelText("Exa API key")).toBeTruthy();
    page("CLI");
    expect(screen.queryByRole("switch", { name: "Web search without tools" })).toBeNull();
    expect(screen.getByRole("switch", { name: "CLI tools on by default" })).toBeTruthy();
  });

  it("a bad value shows the error; a port change offers an engine restart; LAN makes a key first", async () => {
    await open();
    page("API");
    const port = screen.getByRole("textbox", { name: "API port" });
    fireEvent.change(port, { target: { value: "1" } });
    fireEvent.keyDown(port, { key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain("1024 to 65535");
    fireEvent.change(port, { target: { value: "4800" } });
    fireEvent.keyDown(port, { key: "Enter" });
    expect((await screen.findByRole("status")).textContent).toContain("api_port after a restart");
    let restarted = () => {};
    store.restartGate = new Promise<void>((r) => { restarted = r; });
    fireEvent.click(screen.getByRole("button", { name: "Restart engine" }));
    // While it restarts the button says so and takes no second click.
    const busy = await screen.findByRole("button", { name: "Restarting…" });
    expect((busy as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(busy);
    restarted();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Restarting…" })).toBeNull());
    expect(store.calls.filter((c) => c === "restart")).toHaveLength(1);
    fireEvent.click(screen.getByRole("switch", { name: "Other PCs on the network" }));
    await waitFor(() => expect(store.calls.slice(-2)).toEqual(["new key", "set lan_access=true"]));
    expect(await screen.findByRole("button", { name: "Copy API key" })).toBeTruthy();
    expect(screen.getAllByText(/Authorization: Bearer hey-abc123/).length).toBeGreaterThan(0);
  });

  it("the HF token goes to the token call, never to a setting; sampler values and the models folder save", async () => {
    await open();
    page("Downloads");
    const tok = screen.getByLabelText("Hugging Face token");
    fireEvent.change(tok, { target: { value: "hf_x" } });
    fireEvent.keyDown(tok, { key: "Enter" });
    await screen.findByText(/^Saved in Windows Credential Manager/);
    expect(store.calls).toEqual(["hf hf_x"]);
    page("Models");
    const temp = screen.getByRole("textbox", { name: "Temperature" });
    fireEvent.change(temp, { target: { value: "0.6" } });
    fireEvent.blur(temp);
    fireEvent.click(screen.getByRole("button", { name: "Change…" }));
    await waitFor(() => expect(store.calls).toEqual(["hf hf_x", "set param.temperature=0.6", "set models_dir=D:\\LLMTest\\models"]));
  });

  it("the Images page saves the picture size, steps, seed and negative prompt", async () => {
    store.pics = true;
    await open();
    page("Images");
    fireEvent.change(screen.getByRole("combobox", { name: "Picture size" }), { target: { value: "768x512" } });
    const edit = (name: string, v: string) => { const f = screen.getByRole("textbox", { name }); fireEvent.change(f, { target: { value: v } }); fireEvent.blur(f); };
    await screen.findByDisplayValue("random");
    edit("Picture steps", "4");
    edit("Picture seed", "42");
    edit("Negative prompt", "blurry");
    await waitFor(() => expect(store.calls).toEqual(["set image_size=768x512", "set image_steps=4", "set image_seed=42", "set image_negative=blurry"]));
    expect(screen.getByRole("option", { name: "sd_turbo.gguf" })).toBeTruthy();
  });

  it("reads ahead the open chat and a long text, with the same request as the real one; not without focus", async () => {
    store.prefs = { read_ahead: true };
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    render(<App />);
    const box = await screen.findByRole("textbox", { name: "Message" });
    await new Promise((r) => setTimeout(r, 900));
    expect(store.ahead).toHaveLength(0);
    focus.mockReturnValue(true);
    fireEvent.focus(window);
    await waitFor(() => expect(store.ahead).toHaveLength(1), { timeout: 2000 });
    fireEvent.change(box, { target: { value: "short" } });
    const long = "a long pasted text ".repeat(20).trim();
    fireEvent.change(box, { target: { value: long } });
    await waitFor(() => expect(store.ahead).toHaveLength(2), { timeout: 2000 });
    await sendText(long);
    await screen.findByText("Answer number 1");
    expect(store.ahead[1]).toEqual(store.bodies[0]);
    // After the answer: the chat so far, with an empty next message.
    await waitFor(() => expect(store.ahead).toHaveLength(3), { timeout: 2000 });
    expect((store.ahead[2].messages as { role: string; content: string }[]).slice(3).map((m) => [m.role, m.content === ""])).toEqual([["user", false], ["assistant", false], ["user", true]]);
    focus.mockRestore();
  });

  it("does not read ahead in a hidden window that says it has the focus; starts when it is shown", async () => {
    store.prefs = { read_ahead: true };
    store.hidden = true;
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    await new Promise((r) => setTimeout(r, 900));
    expect(store.ahead).toHaveLength(0);
    store.hidden = false;
    act(() => store.events["hey://shown"](undefined));
    await waitFor(() => expect(store.ahead).toHaveLength(1), { timeout: 2000 });
    focus.mockRestore();
  });

  it("Start minimized to the tray: a switch, off by default", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    const sw = await screen.findByRole("switch", { name: "Start minimized to the tray" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(sw);
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
    expect(store.calls).toEqual(["set start_in_tray=true"]);
  });

  it("Keep the model loaded: one switch; the minutes show only while it is off", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    fireEvent.click(await screen.findByText("Models", { selector: "nav[aria-label='Settings pages'] button" }));
    const sw = await screen.findByRole("switch", { name: "Keep the model loaded while Hey runs" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("textbox", { name: "Unload after minutes" })).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Unload after minutes" })).toBeNull());
    expect(sw.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(sw);
    await waitFor(() => expect(store.calls).toEqual(["set idle_unload_minutes=never", "set idle_unload_minutes=5"]));
  });

  it("with Ask before deleting off a chat goes at once", async () => {
    store.prefs = { confirm_delete: false };
    render(<App />);
    await sendText("hello");
    await screen.findByText("Answer number 1");
    fireEvent.pointerDown(screen.getByRole("button", { name: /^Actions for / }), { button: 0, ctrlKey: false });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    await waitFor(() => expect(store.chats).toHaveLength(0));
    expect(screen.queryByText("Delete this chat?")).toBeNull();
  });
});

describe("first-run setup (PLAN 8.5)", () => {
  it("shows on a fresh install, picks the models folder, sets the switches, sends a test, and never shows again", async () => {
    store.prefs = { onboarded: false };
    const { unmount } = render(<App />);
    const dlg = await screen.findByRole("dialog", { name: "Set up Hey" });
    expect((await within(dlg).findByText(/Intel Core i5-8250U/)).textContent).toContain("8 threads");
    expect(within(dlg).getByText(/Memory: 34.0 GB/)).toBeTruthy();
    fireEvent.change(within(dlg).getByRole("textbox", { name: /Where are you/ }), { target: { value: "Karachi, Pakistan" } });
    fireEvent.click(within(dlg).getByRole("button", { name: "Next" }));
    fireEvent.click(within(dlg).getByRole("button", { name: /Pick another folder/ }));
    await waitFor(() => expect(store.calls).toEqual(["set models_dir=D:\\LLMTest\\models", "restart"]));
    expect(await within(dlg).findByText(/Found 2 models: Test MoE, Other MoE/)).toBeTruthy();
    fireEvent.click(within(dlg).getByRole("button", { name: "Next" }));
    expect(within(dlg).getByText(/Hey will use Test MoE/)).toBeTruthy();
    fireEvent.click(within(dlg).getByRole("button", { name: "Next" }));
    fireEvent.click(within(dlg).getByRole("switch", { name: /Use hey in any terminal/ }));
    await waitFor(() => expect(store.calls).toContain("system path=true"));
    fireEvent.click(within(dlg).getByRole("button", { name: "Next" }));
    fireEvent.click(within(dlg).getByRole("button", { name: "Send a test message" }));
    expect(await within(dlg).findByText(/Answer number 1/)).toBeTruthy();
    fireEvent.click(within(dlg).getByRole("button", { name: "Finish" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Set up Hey" })).toBeNull());
    expect(store.calls).toContain("set onboarded=true");
    expect(store.calls).toContain("set location=Karachi, Pakistan");
    unmount();
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    expect(screen.queryByRole("dialog", { name: "Set up Hey" })).toBeNull();
  });

  it("offers the best tested model for the PC, and Ling Tiny if it can run", () => {
    // Real file sizes, in catalog order.
    const all = Object.entries({ granite: 4.23e9, qwen: 18.56e9, nemotron: 17.97e9, "Ling Tiny 8B": 4.39e9 }).map(([name, size]) => ({ name, repo: "r", file: name, size }));
    const offers = (gib: number, disk: number | null = null) => pickOffers(all, gib * 2 ** 30, disk);
    const names = (gib: number, disk: number | null = null) => offers(gib, disk).map((o) => o.name);
    expect(SUGGESTED.filter((c) => c.tags.includes("Tested")).map((c) => c.name)).toEqual(["Granite Tiny 7B", "Nemotron 30B", "Ling Tiny 8B", "Liquid Vision 2B"]);
    const eyes = [...all, { name: "Liquid Vision 2B", repo: "r", file: "lv", size: 1.3e9 }];
    const withEyes = (gib: number) => pickOffers(eyes, gib * 2 ** 30, null).map((o) => o.name);
    expect(withEyes(32)).toEqual(["qwen", "Ling Tiny 8B", "Liquid Vision 2B"]);
    expect(withEyes(8)).toEqual(["Ling Tiny 8B", "Liquid Vision 2B"]);
    expect(withEyes(4)).toEqual(["Liquid Vision 2B"]); // before: nothing
    expect(names(32)).toEqual(["qwen", "Ling Tiny 8B"]);
    expect(names(16)).toEqual(["Ling Tiny 8B"]);
    expect(names(8)).toEqual(["Ling Tiny 8B"]);
    expect(offers(8)[0].why).toContain("close other apps");
    expect(names(4)).toEqual([]);
    expect(names(32, 10e9)).toEqual(["Ling Tiny 8B"]); // no disk space for the big one
  });

  it("someone who already has chats never sees it", async () => {
    store.prefs = { onboarded: false };
    store.chats.push({ id: 99, title: "Old", model: "moe", system_prompt: null, params: {}, thinking: null, pinned: false, created_at: 1, updated_at: 1 } as Chat);
    render(<App />);
    await waitFor(() => expect(store.calls).toContain("set onboarded=true"));
    expect(screen.queryByRole("dialog", { name: "Set up Hey" })).toBeNull();
  });
});

describe("desktop chat", () => {
  it("sends, streams, shows stats, names the chat and stores it", async () => {
    render(<App />);
    await sendText("how does rain form");
    expect(await screen.findByText("Answer number 1")).toBeTruthy();
    expect((await screen.findByTestId("stats")).textContent).toBe("Wrote 2 tokens (15.0/s) · read 10 (50.0/s) · 0.3 s in total");
    expect((await screen.findByTestId("ram")).textContent).toBe("Model uses 4.9 GB RAM · 8.0 GB free");
    expect(screen.getByTestId("ctx").textContent).toBe("42 / 8.2k");
    expect(store.chats[0].title).toBe("how does rain form");
    expect(store.msgs.map((m) => m.role)).toEqual(["user", "assistant"]);
    expect(store.bodies[0]).toMatchObject({ model: "moe", chat_template_kwargs: { enable_thinking: false } });
  });

  it("a thought with thinking off says that it chooses a tool; without tools it is a normal thought", async () => {
    Object.assign(store, { toolModel: true, mode: "thought" });
    render(<App />);
    await sendText("hi");
    await screen.findByText("Answer number 1");
    expect(await screen.findByRole("button", { name: "Short thought to choose a tool" })).toBeTruthy();
    expect(store.msgs.at(-1)!.stats!.tool_thought).toBe(true);
    cleanup();
    Object.assign(store, { toolModel: false, chats: [], msgs: [] });
    render(<App />);
    await sendText("hi");
    expect(await screen.findByRole("button", { name: /^Thought for/ })).toBeTruthy();
  });

  it("a slow read shows a bubble with the time left, until the answer starts", async () => {
    store.mode = "reading";
    render(<App />);
    await sendText("hi");
    const note = await screen.findByRole("note");
    expect(note.textContent).toMatch(/about 2,246 tokens first.*About 2 minutes left\./);
    await screen.findByText("Answer number 1");
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("a raised context shows as an info bubble that stays with the answer", async () => {
    store.mode = "raised";
    render(<App />);
    await sendText("a long text");
    await screen.findByText("Answer number 1");
    expect((await screen.findByRole("note")).textContent).toContain("Your setting stays 8192");
    await waitFor(() => expect(store.msgs.at(-1)!.stats!.note).toContain("raised the context"));
    expect(store.msgs.at(-1)!.content).toBe("Answer number 1");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a quick read shows a note, and its button reads the whole file, also for the next questions", async () => {
    store.mode = "quick";
    render(<App />);
    await sendText("what does the file say");
    fireEvent.click(await screen.findByRole("button", { name: "Read everything (slow)" }));
    await waitFor(() => expect(store.bodies.at(-1)!.hey_read_all).toBe(true));
    await waitFor(() => expect(store.msgs.at(-1)!.versions.length).toBe(2));
    expect(screen.queryByRole("note")).toBeNull();
    await sendText("and now");
    await waitFor(() => expect(store.bodies.length).toBe(3));
    expect(store.bodies.at(-1)!.hey_read_all).toBe(true);
  });

  it("stop keeps the partial answer and marks it stopped", async () => {
    store.mode = "slow";
    render(<App />);
    await sendText("long one");
    await screen.findByText(/^Answer/);
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop (Esc)" })).toBeNull());
    const a = store.msgs.find((m) => m.role === "assistant")!;
    expect(a.content).toBe("Answer ");
    expect(a.stats?.finish).toBe("stopped");
    expect(screen.getByText(/stopped/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Continue the answer" })).toBeTruthy();
  });

  it("the message box is off during an answer; Stop turns it on again with the cursor in it", async () => {
    store.mode = "slow";
    render(<App />);
    await sendText("long one");
    await screen.findByText(/^Answer/);
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(box.disabled).toBe(true);
    expect((screen.getByRole("button", { name: /^New chat/ }) as HTMLButtonElement).disabled).toBe(true);
    box.blur(); // a real browser does this by itself
    fireEvent.click(screen.getByRole("button", { name: "Stop (Esc)" }));
    await waitFor(() => expect(box.disabled).toBe(false));
    expect(document.activeElement).toBe(box);
  });

  it("after an answer and after an error the message box is on again", async () => {
    render(<App />);
    const box = await screen.findByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await sendText("q");
    await screen.findByText("Answer number 1");
    await waitFor(() => expect(box.disabled).toBe(false));
    store.mode = "ram";
    await sendText("q2");
    await screen.findByRole("alert");
    expect(box.disabled).toBe(false);
  });

  it("the view follows new text, stays where the user scrolled up to, and a new message goes down again", async () => {
    render(<App />);
    await sendText("one");
    await screen.findByText("Answer number 1");
    const el = screen.getByTestId("scroller");
    let height = 1000;
    Object.defineProperties(el, { scrollHeight: { get: () => height }, clientHeight: { get: () => 400 } });
    const move = (top: number) => { el.scrollTop = top; fireEvent.scroll(el); };
    const down = () => screen.queryByRole("button", { name: "Go to the newest text" });
    move(600);
    expect(down()).toBeNull();
    move(570); // a small move up is enough
    height = 1500;
    fireEvent.scroll(el); // growth alone does not turn it on
    expect(down()).toBeTruthy();
    fireEvent.click(down()!);
    await waitFor(() => expect(el.scrollTop).toBe(1500));
    expect(down()).toBeNull();
    fireEvent.scroll(el);
    const up = () => screen.queryByRole("button", { name: "Go to the start of the chat" });
    expect(up()).toBeNull(); // at the bottom: no arrows
    move(500);
    expect(down() && up()).toBeTruthy();
    fireEvent.click(up()!);
    expect(el.scrollTop).toBe(0);
    fireEvent.scroll(el);
    expect(up()).toBeNull(); // at the start: only down
    expect(down()).toBeTruthy();
    await sendText("two");
    await waitFor(() => expect(el.scrollTop).toBe(1500));
    expect(down()).toBeNull();
  });

  it("regenerate keeps both versions and switches between them", async () => {
    render(<App />);
    await sendText("q");
    await screen.findByText("Answer number 1");
    fireEvent.click(screen.getByRole("button", { name: "Regenerate" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(screen.getByLabelText("Answer version").textContent).toBe("2/2");
    fireEvent.click(screen.getByRole("button", { name: "Previous version" }));
    expect(await screen.findByText("Answer number 1")).toBeTruthy();
    expect(store.msgs.find((m) => m.role === "assistant")!.active).toBe(0);
  });

  it("keeps the text when the engine stops halfway; Retry makes a new version, not a second answer", async () => {
    render(<App />);
    store.mode = "crash";
    await sendText("tell me");
    expect((await screen.findByRole("alert")).textContent).toContain("not reachable");
    expect(screen.getByTestId("msg-assistant").textContent).toContain("not complete");
    expect(store.msgs.map((m) => [m.role, m.content])).toEqual([["user", "tell me"], ["assistant", "Answer "]]);
    store.mode = "ok";
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    await waitFor(() => expect(store.msgs).toHaveLength(2));
    expect(store.msgs[1].versions.map((v) => v.content)).toEqual(["Answer ", "Answer number 2"]);
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false);
    // Continue that breaks: the longer text is kept, and Retry goes on with it.
    store.msgs[1] = { ...store.msgs[1], stats: { finish: "length" } };
    fireEvent.focus(window);
    fireEvent.click(await screen.findByRole("button", { name: "Continue the answer" }));
    store.mode = "crash";
    await screen.findByRole("alert").catch(() => {});
    expect(store.msgs).toHaveLength(2);
  });

  it("selected text of another app: a new chat with quick actions, or the user's own question", async () => {
    render(<App />);
    await sendText("old chat");
    await screen.findByText("Answer number 1");
    act(() => store.events["hey://selection"]("Hola\r\nmundo "));
    await screen.findByRole("button", { name: "Remove Selected text" });
    expect(screen.queryByText("Answer number 1")).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "Language" }), { target: { value: "Urdu" } });
    fireEvent.click(screen.getByRole("button", { name: "Translate to" }));
    await screen.findByText("Answer number 2");
    const sent = (store.bodies[1] as { messages: { content: string }[] }).messages.at(-1)!.content;
    expect(sent).toBe("File Selected text:\n```\nHola\nmundo\n```\n\nTranslate this text to Urdu. Answer only with the translation.");
    expect(localStorage.getItem("hey.translateTo")).toBe("Urdu");
    expect(screen.queryByRole("button", { name: "Explain" })).toBeNull();
    // Typing hides the buttons: the own question goes with the text.
    act(() => store.events["hey://selection"]("Hola"));
    await screen.findByRole("button", { name: "Explain" });
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "which language?" } });
    expect(screen.queryByRole("button", { name: "Explain" })).toBeNull();
    // The numbers of the menu.
    cleanup();
    render(<App />);
    act(() => store.events["hey://selection"]("Hola"));
    const names = within(await screen.findByRole("group", { name: "What to do with the text" })).getAllByRole("button").map((b) => b.textContent!.replace(/\s+/g, ""));
    expect(names).toEqual(["1Answer", "2Improve", "3Explain", "4Summarize", "5MakeDetailed", "6ListKeyPoints", "7Autocomplete", "8FixGrammar&Spelling", "9Translateto"]);
    const n = store.bodies.length;
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Message" }), { key: "8" });
    await waitFor(() => expect(store.bodies).toHaveLength(n + 1));
    expect(JSON.stringify(store.bodies.at(-1))).toContain("Correct the grammar and spelling");
    act(() => store.events["hey://selection"](""));
    expect(await screen.findByText("No selected text was found.")).toBeTruthy();
  });

  it("a new chat starts with the thinking level from Settings; an own choice and old chats stay", async () => {
    store.prefs = { new_chat_thinking: "high" };
    store.chats.push({ id: 99, title: "Old", model: "moe", system_prompt: null, params: {}, thinking: null, pinned: false, created_at: 1, updated_at: 1 } as Chat);
    render(<App />);
    const think = () => screen.getByRole("combobox", { name: "Thinking" }) as HTMLSelectElement;
    await waitFor(() => expect(think().value).toBe("high"));
    await sendText("hard question");
    await screen.findByText("Answer number 1");
    expect(store.bodies[0]).toMatchObject({ reasoning_effort: "high" });
    expect(store.chats.at(-1)).toMatchObject({ thinking: true, params: { reasoning_effort: "high" } });
    await waitFor(() => expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Old" }));
    await waitFor(() => expect(think().value).toBe("off"));
    fireEvent.click(screen.getByRole("button", { name: /New chat/ }));
    await waitFor(() => expect(think().value).toBe("high"));
    fireEvent.change(think(), { target: { value: "off" } });
    await waitFor(() => expect(think().value).toBe("off"));
    await sendText("easy question");
    await screen.findByText("Answer number 2");
    expect(store.bodies[1]).toMatchObject({ chat_template_kwargs: { enable_thinking: false } });
  });

  it("edit and resend replaces the question and the answer", async () => {
    render(<App />);
    await sendText("first question");
    await screen.findByText("Answer number 1");
    fireEvent.click(screen.getByRole("button", { name: "Edit and resend" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Edit message" }), { target: { value: "better question" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and send" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.msgs.map((m) => m.content)).toEqual(["better question", "Answer number 2"]);
    expect((store.bodies[1].messages as { content: string }[]).at(-1)!.content).toBe("better question");
  });

  it("RAM error shows a card with Load anyway, which resends with the override", async () => {
    store.mode = "ram";
    render(<App />);
    await sendText("hi");
    expect((await screen.findByRole("alert")).textContent).toContain("needs about 9.0 GB");
    store.mode = "ok";
    fireEvent.click(screen.getByRole("button", { name: "Load anyway" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.bodies[1].hey_load_anyway).toBe(true);
  });

  it("a model too big for the graphics card asks once, and the chat keeps the choice", async () => {
    store.mode = "card";
    render(<App />);
    await sendText("hi");
    expect((await screen.findByRole("alert")).textContent).toContain("on the graphics card");
    expect(store.bodies[0].hey_gpu).toBe("ask");
    expect(screen.getByRole("button", { name: "Run anyway" })).toBeTruthy();
    store.mode = "ok";
    fireEvent.click(screen.getByRole("button", { name: "Run without GPU" }));
    expect(await screen.findByText("Answer number 2")).toBeTruthy();
    expect(store.bodies[1].hey_gpu).toBe("off");
    // The next message of the same chat: no question, the same choice.
    await sendText("and more");
    await screen.findByText("Answer number 3");
    expect(store.bodies[2].hey_gpu).toBe("off");
    expect(store.chats[0].params.gpu).toBe("off");
  });

  it("no internet: the web button is off with the reason, no web tools are sent, and both come back", async () => {
    Object.assign(store, { toolModel: true, offline: true });
    render(<App />);
    const off = await screen.findByRole("button", { name: /No internet connection/ });
    expect((off as HTMLButtonElement).disabled).toBe(true);
    await sendText("what is the news");
    await screen.findByText("Answer number 1");
    expect(store.bodies[0].tools).toBeUndefined();
    expect((store.bodies[0].messages as { content: string }[])[0].content).toContain("no internet access");
    expect(store.calls).not.toContain("web_set false"); // the saved switch stays
    // Wrench on: the other tools stay, the two web tools go.
    fireEvent.click(screen.getByRole("button", { name: /^Tools/ }));
    await sendText("list my files");
    await screen.findByText("Answer number 2");
    const names = (store.bodies[1].tools as { function: { name: string } }[]).map((t) => t.function.name);
    expect(names.length).toBeGreaterThan(0);
    expect(names.some((n) => n.startsWith("web_"))).toBe(false);
    expect((store.bodies[1].messages as { content: string }[])[0].content).toContain("no internet");
    fireEvent.click(screen.getByRole("button", { name: /^Tools/ }));
    store.offline = false; // the next status check sees it
    const on = await screen.findByRole("button", { name: /Web search on/ }, { timeout: 7000 });
    expect((on as HTMLButtonElement).disabled).toBe(false);
    await sendText("and now");
    await screen.findByText("Answer number 3");
    expect((store.bodies[2].tools as { function: { name: string } }[]).map((t) => t.function.name)).toContain("web_search");
  }, 15000);

  it("exports the chat as Markdown through the Save dialog", async () => {
    render(<App />);
    await sendText("export me");
    await screen.findByText("Answer number 1");
    const trigger = screen.getByRole("button", { name: "Chat actions" });
    await act(async () => { fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: "mouse" }); });
    fireEvent.click(await screen.findByRole("menuitem", { name: /Export as Markdown/ }));
    await waitFor(() => expect(store.saved).not.toBeNull());
    expect(store.saved!.name).toBe("export me.md");
    expect(store.saved!.text).toContain("## You\n\nexport me");
    expect(store.saved!.text).toContain("## Assistant\n\nAnswer number 1");
    expect(await screen.findByText("Saved C:\\x\\export me.md")).toBeTruthy();
  });

  it("says when another app has the API port, and can keep the new one", async () => {
    store.portUser = "misterdownloadmanager";
    render(<App />);
    expect(await screen.findByText(/Port 4747 is used by misterdownloadmanager, so Hey uses port 14747 now/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Always use 14747" }));
    await waitFor(() => expect(screen.queryByText(/is used by misterdownloadmanager/)).toBeNull());
    expect(store.prefs.api_port).toBe(14747);
  });

  it("shows a banner only when another app switched the model after this window used it", async () => {
    store.loaded = ["other"];
    render(<App />);
    await screen.findByRole("textbox", { name: "Message" });
    await new Promise((r) => setTimeout(r, 300));
    expect(screen.queryByText(/Another app switched/)).toBeNull(); // not used yet: no banner
    store.loaded = ["moe"];
    await sendText("hi");
    await screen.findByText("Answer number 1");
    store.loaded = ["other"];
    expect(await screen.findByText(/Another app switched the model to Other MoE/, {}, { timeout: 7000 })).toBeTruthy();
  }, 10000);
});

describe("UI points of 2026-12-25", () => {
  it("the same failed tool step is not run again, and the second time Hey stops", async () => {
    Object.assign(store, { mode: "fail", toolModel: true, toolsOn: true, toolPlan: ["list_dir", "list_dir", "list_dir", "list_dir"] });
    render(<App />);
    await sendText("list");
    expect(await screen.findByText(/same failed step again and again/)).toBeTruthy();
    expect(store.calls.filter((c) => c.startsWith("tool list_dir"))).toHaveLength(1);
  });

  it("a failure after tool steps, on another page, stays in the chat with its steps; Retry makes no second answer", async () => {
    Object.assign(store, { mode: "fail", toolModel: true, toolsOn: true, toolPlan: ["list_dir", "list_dir", "list_dir"] });
    const view = render(<App />);
    await sendText("list");
    fireEvent.click(screen.getByRole("button", { name: "Models" }));
    await waitFor(() => expect(store.msgs).toHaveLength(2));
    expect(store.msgs[1].stats!.error!.message).toMatch(/same failed step/);
    view.unmount(); // a restart of Hey
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "list" }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/same failed step/);
    expect(screen.getByRole("list", { name: "Tool steps" }).textContent).toContain("list_dir");
    expect(screen.queryByRole("button", { name: "Continue the answer" })).toBeNull();
    store.mode = "thought"; // this fake answers without tools
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/Answer number/)).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(store.msgs).toHaveLength(2);
    expect(store.msgs[1].versions).toHaveLength(1);
  });

  it("a failed answer is not sent to the model; a failed new version keeps the good answer", async () => {
    render(<App />);
    store.mode = "ram";
    await sendText("one");
    await screen.findByRole("alert");
    store.mode = "ok";
    await sendText("two");
    await screen.findByText(/Answer number/);
    expect((store.bodies.at(-1)!.messages as { content: string }[]).filter((m) => !m.content)).toEqual([]);
    expect(JSON.stringify(store.bodies.at(-1))).not.toContain("free RAM");
    store.mode = "ram";
    fireEvent.click(await screen.findByRole("button", { name: "Regenerate" }));
    await waitFor(() => expect(store.msgs.at(-1)!.stats!.error).toBeTruthy());
    expect(store.msgs.at(-1)!.content).toMatch(/Answer number/);
    expect(store.msgs.at(-1)!.versions).toHaveLength(1);
  });

  it("the working chat has a sign, and a click goes back to it from Models; Chat on a model does not break it", async () => {
    store.mode = "slow";
    render(<App />);
    await sendText("long one");
    await screen.findByText("Answer");
    expect(screen.getByRole("img", { name: "Hey is working" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Models" }));
    fireEvent.click((await screen.findAllByRole("button", { name: "Chat" }))[0]);
    expect(await screen.findByText(/still writing an answer/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^long one/ }));
    expect(await screen.findByText("Answer")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Stop/ }));
    await waitFor(() => expect(screen.queryByRole("img", { name: "Hey is working" })).toBeNull());
    expect(store.msgs.at(-1)!.content).toBe("Answer ");
  });

  it("the location setting goes to the model", async () => {
    store.prefs = { location: "Karachi, Pakistan" };
    render(<App />);
    await sendText("Hi");
    await waitFor(() => expect(JSON.stringify(store.bodies.at(-1))).toContain("The user is in Karachi, Pakistan."));
  });

  it("a found model goes to the user's list and can be removed", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.change(await screen.findByPlaceholderText(/For example: qwen3/), { target: { value: "dense" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(screen.queryByRole("region", { name: "Your list" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: /org\/dense-GGUF/ }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    fireEvent.click(within(d).getByRole("button", { name: "Add to my list" }));
    expect(await within(d).findByRole("button", { name: "Remove from my list" })).toBeTruthy();
    expect(store.calls).toContain("set saved_model.org/dense-GGUF=true");
    fireEvent.click(within(d).getAllByRole("button", { name: "Close" }).at(-1)!);
    const list = await screen.findByRole("region", { name: "Your list" });
    expect(await within(list).findByText("18.0 GB")).toBeTruthy();
    expect(screen.getByText("In your list")).toBeTruthy();
    fireEvent.click(within(list).getByRole("button", { name: "Remove dense-GGUF from my list" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Your list" })).toBeNull());
    expect(store.calls).toContain("set saved_model.org/dense-GGUF=none");
  });

  it("a model that Hey suggests cannot go to the list too", async () => {
    const { Tooltip } = await import("radix-ui");
    const { ModelDetails } = await import("./components/ModelDetails");
    const { SUGGESTED } = await import("./lib/catalog");
    render(<Tooltip.Provider><ModelDetails repo={SUGGESTED[0].repo} ram={null} saved={false} onSave={() => {}} onClose={() => {}} onDownload={() => {}} /></Tooltip.Provider>);
    expect(await screen.findByText("In the suggested models")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Add to my list" })).toBeNull();
  });

  it("a saved model is there after a restart and opens its files", async () => {
    store.prefs = { saved_models: ["org/dense-GGUF"] };
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.click(await screen.findByRole("button", { name: "Choose a file of dense-GGUF" }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    expect(await within(d).findByRole("button", { name: "Download dense-Q4" })).toBeTruthy();
  });

  it("details of a found model: Hey reads the type from a file when the repo does not say it", async () => {
    store.hfMoe = false;
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.change(await screen.findByPlaceholderText(/For example: qwen3/), { target: { value: "dense" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/dense-GGUF/ }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    expect(await within(d).findByText(/^Not MoE: files over 3 GB are slow/)).toBeTruthy();
    expect(within(d).queryByText("MoE")).toBeNull();
    expect(within(d).getByText("Yes, the engine can load this type")).toBeTruthy();
    expect(within(d).getByText("Works with Hey", { selector: "span" })).toBeTruthy();
  });

  it("Ling 3.3: no green tag in the list or the details, although the type name is known", async () => {
    Object.assign(store, { unsure: true, params: 564e9 });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.change(await screen.findByPlaceholderText(/For example: qwen3/), { target: { value: "dense" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByText("Too big for this PC")).toBeTruthy();
    expect(screen.getByText("Apr 2026 · 5 downloads")).toBeTruthy();
    expect(screen.getByText("Aug 2025 · OpenAI gpt-oss-20b")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: /org\/dense-GGUF/ }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    expect(await within(d).findByText("May not load")).toBeTruthy();
    expect(within(d).getByText(/newer form of the model type "dory2"/)).toBeTruthy();
    expect(screen.queryByText("Works with Hey")).toBeNull();
  });

  it("says before the download that the engine cannot load the model type", async () => {
    store.known = false;
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.change(await screen.findByPlaceholderText(/For example: qwen3/), { target: { value: "dense" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByText("Will not load")).toBeTruthy(); // in the list, before a click
    fireEvent.click(await screen.findByRole("button", { name: /org\/dense-GGUF/ }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    expect(await within(d).findByText(/does not know the model type "dory2"/)).toBeTruthy();
    fireEvent.click(within(d).getByRole("button", { name: "Download dense-Q4" }));
    const ask = await screen.findByRole("dialog", { name: /Download dense-Q4/ });
    expect((await within(ask).findAllByText(/does not know the model type/)).length).toBeGreaterThan(0);
  });

  it("a found model opens a window with facts and one row for a split file; an empty field clears the list", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    const q = await screen.findByPlaceholderText(/For example: qwen3/);
    fireEvent.change(q, { target: { value: "dense" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/dense-GGUF/ }));
    const d = await screen.findByRole("dialog", { name: "org/dense-GGUF" });
    expect(await within(d).findByText("30.0B")).toBeTruthy();
    expect(d.textContent).toContain("in 2 parts");
    expect(within(d).getByText("Download size").nextSibling!.textContent).toBe("18.0 GB"); // both parts
    expect(d.textContent).toContain("mit");
    fireEvent.click(within(d).getByRole("button", { name: "Download dense-Q4" }));
    const ask = await screen.findByRole("dialog", { name: /Download dense-Q4/ });
    expect((await within(ask).findAllByText(/dense-Q4\/x\/dense-Q4-0000/)).length).toBe(2);
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    fireEvent.change(q, { target: { value: "" } });
    expect(screen.queryByRole("button", { name: /org\/dense-GGUF/ })).toBeNull();
  });
});

describe("quick window", () => {
  it("shows the news example and no role", async () => {
    store.label = "quick";
    render(<App />);
    expect(await screen.findByRole("button", { name: "What is top news today" })).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Role" })).toBeNull();
  });

  it("has the less used buttons in one menu, and shows Tools as a button only while on", async () => {
    store.label = "quick";
    store.toolModel = true;
    render(<App />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Model" }).textContent).toContain("Test MoE"));
    for (const name of [/^Tools/, /^Web search/, /^Create image/, /^Chat settings/, /^Attach images/]) expect(screen.queryByRole("button", { name })).toBeNull();
    const think = screen.getByRole("combobox", { name: "Thinking" }) as HTMLSelectElement;
    expect([...think.options].map((o) => o.value)).toEqual(["off", "low", "medium", "high"]);
    expect(think.value).toBe("off");
    fireEvent.change(think, { target: { value: "high" } });
    await waitFor(() => expect(think.value).toBe("high"));
    expect(screen.getByTestId("ctx").textContent).toBe("0 / 8.2k");
    fireEvent.keyDown(screen.getByRole("button", { name: "More options" }), { key: "Enter" });
    expect((await screen.findByRole("menuitemcheckbox", { name: "Web search" })).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /^Tools/ }));
    await waitFor(() => expect(screen.getByRole("menuitemcheckbox", { name: /^Tools/ }).getAttribute("aria-checked")).toBe("true"));
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect((await screen.findByRole("button", { name: /^Tools on/ })).getAttribute("aria-pressed")).toBe("true");
  });

  it("has a compact header: chat list overlay, new chat, open in full window, pin", async () => {
    store.label = "quick";
    render(<App />);
    expect(screen.queryByRole("complementary", { name: "Chats" })).toBeNull(); // sidebar collapsed
    await sendText("Hi from quick");
    await screen.findByText(/number 1/);
    fireEvent.click(screen.getByRole("button", { name: "Open in full window" }));
    fireEvent.click(screen.getByRole("button", { name: /^Pin/ }));
    expect(store.calls).toEqual(["full 1", "pin true"]);
    expect(screen.getByRole("button", { name: /^Unpin/ }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Chats" }));
    const list = screen.getByRole("complementary", { name: "Chats" });
    expect(list.textContent).toContain("Hi from quick");
    fireEvent.click(screen.getByRole("button", { name: "Close the chat list" }));
    expect(screen.queryByRole("complementary", { name: "Chats" })).toBeNull();
  });

  it("Esc stops an answer first, then hides the window", async () => {
    store.label = "quick";
    store.mode = "slow";
    render(<App />);
    await sendText("Long one");
    await screen.findByText(/^Answer/);
    fireEvent.keyDown(window, { key: "Escape" });
    await screen.findByText(/stopped/);
    expect(store.calls).not.toContain("hide");
    // The key handler is re-attached after the render that ends the answer.
    await waitFor(() => {
      fireEvent.keyDown(window, { key: "Escape" });
      expect(store.calls).toContain("hide");
    });
  });

  it("the full window opens a chat sent over from the quick window, and tray New chat", async () => {
    render(<App />);
    await sendText("First");
    await screen.findByText(/number 1/);
    fireEvent.click(screen.getByRole("button", { name: /New chat/ }));
    await waitFor(() => expect(screen.queryByText(/number 1/)).toBeNull());
    await act(async () => store.events["hey://open-chat"](1));
    await screen.findByText(/number 1/);
    await act(async () => store.events["hey://new-chat"](null));
    await waitFor(() => expect(screen.queryByText(/number 1/)).toBeNull());
    expect(screen.queryByRole("button", { name: "Open in full window" })).toBeNull();
  });

  it("an empty new chat takes the model last used in the other window when this window gets focus", async () => {
    render(<App />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Model" }).textContent).toContain("Test MoE"));
    localStorage.setItem("hey.lastModel", "other");
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    await waitFor(() => expect(screen.getByRole("button", { name: "Model" }).textContent).toContain("Other MoE"));
  });
});

describe("Models page (PLAN 7.4-7.6)", () => {
  const openModels = async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    return screen.findByRole("region", { name: "Installed models" });
  };

  it("model settings: context with a live RAM estimate and a reload notice; Reset to recommended", async () => {
    store.qwen = true;
    const list = await openModels();
    const card = within(list).getByText("Qwen3 30B").closest("li")!;
    fireEvent.click(within(card).getByRole("button", { name: "Model settings" }));
    const panel = within(card).getByRole("group", { name: "Settings for Qwen3 30B" });
    // 18 GB file + 98304 B/token x 8192 + 0.5 GB
    expect(within(panel).getByTestId("ram-estimate").textContent).toContain("About 19.3 GB RAM");
    fireEvent.change(within(panel).getByRole("slider", { name: "Context" }), { target: { value: "16384" } });
    expect(within(panel).getByTestId("ram-estimate").textContent).toContain("About 20.1 GB RAM");
    expect(within(panel).getByText("Saving reloads the model.")).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "Save context" }));
    expect(await screen.findByText("Qwen3 30B reloads with 16k tokens.")).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "Reset to recommended" }));
    await waitFor(() => expect(store.calls).toContain('params Qwen3-30B-A3B-Q4_K_M {"temperature":0.7,"top_p":0.8,"top_k":20,"min_p":0}'));
    expect(store.calls).toContain("ctx Qwen3-30B-A3B-Q4_K_M 16384");
    expect((within(panel).getByRole("textbox", { name: "Temperature for Qwen3 30B" }) as HTMLInputElement).value).toBe("0.7");
  });

  it("shows every field of an installed model", async () => {
    const list = await openModels();
    const card = within(list).getByText("Test MoE").closest("li")!;
    for (const t of ["moe.gguf · 4.0 GB", "7.0B total, about 1.0B active", "granitehybrid", "Q4_K_M", "32k tokens", "21.4 tok/s (median)", "2 h ago", "Loaded", "Thinking"]) {
      expect(within(card).getByText(t, { exact: false })).toBeTruthy();
    }
    const other = within(list).getByText("Other MoE").closest("li")!;
    expect(within(other).getByText("not measured yet")).toBeTruthy();
    expect(within(other).getByText("never")).toBeTruthy();
    expect(within(other).getByText("MoE")).toBeTruthy();
    const sugg = within(screen.getByRole("region", { name: "Suggested models" }));
    expect(sugg.getAllByText("MoE")).toHaveLength(SUGGESTED.length - 1);
    expect(sugg.queryByText("Qwen3 30B")).toBeNull(); // not suggested any more
    expect(within(sugg.getByText("Liquid Vision 2B").closest("li")!).queryByText("MoE")).toBeNull();
  });

  it("shows each tag of a suggested model once", async () => {
    Object.assign(store, { liquid: true, toolModel: true, visionModel: true }); // the catalog and the file both say Tools, Thinking and Vision
    const list = await openModels();
    const card = within(list).getByText("Liquid Vision 2B").closest("li")!;
    for (const t of ["Tools", "Thinking", "Vision"]) expect(within(card).getAllByText(t)).toHaveLength(1);
  });

  it("lists a model again that was deleted and downloaded a second time", async () => {
    const job = (state: Download["state"]) => [{ id: "LFM3-VL-2B/LFM3-VL-2B-Q4_K_M.gguf", state, size: 1e9, done: 1e9, speed: 0, error: null, moe: false } as unknown as Download];
    const list = await openModels();
    const shows = (yes: boolean) => waitFor(() => expect(within(list).queryAllByText("Liquid Vision 2B")).toHaveLength(yes ? 1 : 0), { timeout: 4000 });
    Object.assign(store, { liquid: true, jobs: job("done") });
    await shows(true);
    Object.assign(store, { liquid: false, jobs: [] }); // deleted
    fireEvent.click(within(within(list).getByText("Other MoE").closest("li")!).getByRole("button", { name: "Load" })); // refreshes the list
    await shows(false);
    store.jobs = job("running");
    await screen.findByRole("button", { name: "Pause" }, { timeout: 4000 }); // the page has seen the second download
    Object.assign(store, { liquid: true, jobs: job("done") });
    await shows(true);
  }, 15000);

  it("tests a model: progress, Stop, results per step, and the result stays on the card", async () => {
    store.mode = "slow";
    const list = await openModels();
    const card = within(list).getByText("Test MoE").closest("li")!;
    fireEvent.click(within(card).getByRole("button", { name: "Test" }));
    let box = await screen.findByRole("dialog", { name: "Model test · Test MoE" });
    expect(within(box).getByRole("status").textContent).toContain("Step 1 of 8: Loads and answers");
    await waitFor(() => expect(store.bodies).toHaveLength(1));
    fireEvent.keyDown(box, { key: "Escape" }); // stops like the Stop button, and the window stays
    expect((await within(box).findByRole("alert")).textContent).toContain("You stopped the test");
    expect(localStorage.getItem("hey.modelTest")).toBeNull();
    store.mode = "ok";
    fireEvent.click(within(box).getByRole("button", { name: "Test again" }));
    // The fake model always says "Answer number N"; it has no tools.
    expect((await within(box).findByTestId("test-result")).textContent).toContain("Weak: 1 of 7");
    expect(within(box).getAllByLabelText("Failed")).toHaveLength(5);
    expect(within(box).getByLabelText("Needs thinking")).toBeTruthy();
    expect(within(box).getByText("Works only with thinking on.", { selector: "span" })).toBeTruthy();
    expect(within(box).getByText("The right answer is Pixel. Thinking did not help.", { selector: "span" })).toBeTruthy();
    expect(store.bodies.at(-2)).toMatchObject({ model: "moe", chat_template_kwargs: { enable_thinking: false } });
    expect(store.bodies.at(-1)).toMatchObject({ model: "moe", reasoning_effort: "medium" });
    expect(store.msgs).toHaveLength(0);
    fireEvent.click(within(box).getAllByRole("button", { name: "Close" }).at(-1)!);
    fireEvent.click(await within(card).findByRole("button", { name: /^Test: 1 of 7 · 15\.0 tok\/s · Weak$/ }));
    box = await screen.findByRole("dialog", { name: "Model test · Test MoE" });
    expect(within(box).getByTestId("test-result")).toBeTruthy(); // the saved result, no new run
    expect(store.bodies).toHaveLength(14); // 1 stopped, 7 steps, 6 second tries
    expect(within(card).getByText("Test again")).toBeTruthy();
  });

  it("renames only the display name", async () => {
    const list = await openModels();
    const card = within(list).getByText("Other MoE").closest("li")!;
    fireEvent.click(within(card).getByRole("button", { name: "Rename" }));
    const input = within(card).getByRole("textbox", { name: "Model name" });
    fireEvent.change(input, { target: { value: "My fast one" } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.blur(input);
    await waitFor(() => expect(within(list).getByText("My fast one")).toBeTruthy());
    expect(store.calls).toContain("rename other My fast one");
    expect(within(list).getByText("other.gguf · 4.0 GB", { exact: false })).toBeTruthy();
  });

  it("deletes only after a confirm", async () => {
    const list = await openModels();
    fireEvent.pointerDown(within(list).getByRole("button", { name: "More for Other MoE" }), { button: 0, ctrlKey: false });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    expect(store.calls).not.toContain("remove other");
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    await waitFor(() => expect(store.calls).toContain("remove other"));
  });

  it("a model too big for the Recycle Bin asks again before it is deleted for good", async () => {
    store.tooBig = true;
    const list = await openModels();
    fireEvent.pointerDown(within(list).getByRole("button", { name: "More for Other MoE" }), { button: 0, ctrlKey: false });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("dialog", { name: "Delete Other MoE for good?" });
    expect(within(dialog).getByText(/9.4 GB.*You cannot undo this/)).toBeTruthy();
    expect(store.calls.some((c) => c.startsWith("remove"))).toBe(false);
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete for good" }));
    await waitFor(() => expect(store.calls).toContain("remove other for good"));
  });

  it("suggested models show live size, the uncensored note, and download both vision files after a confirm", async () => {
    await openModels();
    const sugg = screen.getByRole("region", { name: "Suggested models" });
    await waitFor(() => expect(within(sugg).getAllByText("5.0 GB").length).toBeGreaterThan(3));
    expect(within(sugg).getAllByText("10.0 GB")).toHaveLength(3); // Kimi-VL, LFM3-VL and Gemma 4: model + mmproj
    expect(within(sugg).getAllByText("This model does not refuse harmful requests. You are responsible for its use.").length).toBe(9);
    const vl = within(sugg).getByText("Kimi Vision 16B").closest("li")!;
    fireEvent.click(within(vl).getByRole("button", { name: "Download" }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByText("Kimi-VL-A3B-Thinking-2506/mmproj-Kimi-VL-A3B-Thinking-2506-Q8_0.gguf");
    expect(store.calls.filter((c) => c.startsWith("download"))).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(store.calls.filter((c) => c.startsWith("download")).length).toBe(2));
    expect(store.calls).toContain("download ggml-org/Kimi-VL-A3B-Thinking-2506-GGUF Kimi-VL-A3B-Thinking-2506-Q4_K_M.gguf Kimi-VL-A3B-Thinking-2506");
  });

  it("image models have their own section; SD-Turbo downloads with its TAESD helper into the image models folder", async () => {
    await openModels();
    const sec = screen.getByRole("region", { name: "Image models" });
    expect(within(sec).getByText("No image model yet.")).toBeTruthy();
    fireEvent.click(within(sec).getByRole("button", { name: "Download" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Download" }));
    await waitFor(() => expect(store.calls.filter((c) => c.startsWith("download"))).toEqual([
      "download madebyollin/taesd diffusion_pytorch_model.safetensors taesd image",
      "download Green-Sky/SD-Turbo-GGUF sd_turbo-f16-q8_0.gguf - image",
    ]));
  });

  it("an installed image model shows its size and type", async () => {
    Object.assign(store, { pics: true, prefs: { paths: { data: "C:\\d", logs: "C:\\l", app: "C:\\Hey", images: "C:\\pics", taesd: "C:\\t\\taesd.safetensors" } } });
    await openModels();
    const sec = screen.getByRole("region", { name: "Image models" });
    const row = (await within(sec).findByText("sd_turbo.gguf")).closest("li")!;
    expect(row.textContent).toContain("Image");
    expect(row.textContent).toContain("2.0 GB");
    expect(row.textContent).toContain("Default");
  });

  it("says if a model fits this PC, and shows fixed colored tags", async () => {
    await openModels();
    const sugg = screen.getByRole("region", { name: "Suggested models" });
    // 16 GB RAM: 5 GB file -> 6.5 GB need (38%), the 10 GB vision pair -> 11.5 GB (67%).
    await waitFor(() => expect(within(sugg).getAllByText("Runs well on this PC. Needs about 6 GB of your 16 GB RAM.").length).toBe(SUGGESTED.filter((c) => !c.mmproj).length));
    expect(within(sugg).getAllByText("Runs, but close other apps first. Needs about 11 GB of your 16 GB RAM.")).toHaveLength(3);
    // The ones that need more RAM are last.
    expect(within(sugg).getAllByRole("listitem").slice(-3).every((li) => /close other apps/.test(li.textContent!))).toBe(true);
    const installed = screen.getByRole("region", { name: "Installed models" });
    expect(within(installed).getAllByText(/^Runs well on this PC/).length).toBeGreaterThan(0);
    const coding = within(sugg).getAllByText("Coding")[0];
    expect(coding.className).toContain("bg-sky-100");
    expect(within(sugg).getAllByText("Vision")[0].className).toContain("bg-violet-100");
  });

  it("an installed suggested model gets its short name once", async () => {
    store.granite = true;
    const list = await openModels();
    await waitFor(() => expect(store.calls).toContain("rename granite-4.0-h-tiny-Q4_K_M Granite Tiny 7B"));
    expect(await within(list).findByText("Granite Tiny 7B")).toBeTruthy();
    expect(store.calls.filter((c) => c.startsWith("rename")).length).toBe(1); // models with own names are left alone
    expect(within(screen.getByRole("region", { name: "Suggested models" })).getByText(/Granite 4.0 H-Tiny$/)).toBeTruthy(); // official name, small
  });

  it("guesses tags for models that are not in the catalog", () => {
    const m = (id: string, active: number | null, moe = true, vision = false) =>
      ({ id, moe, params: { total: 30e9, active, label: null }, capabilities: { thinking: "none", tools: false, vision } }) as unknown as ModelInfo;
    expect(guessTags(m("Qwen3-Coder-30B-A3B-Instruct-Q4_K_M", 3.3e9))).toEqual(["Coding"]);
    expect(guessTags(m("granite-4.0-h-tiny-Q4_K_M", 1.5e9))).toEqual(["General", "Fastest"]);
    expect(guessTags(m("Qwen3-VL-30B-A3B", 3.3e9, true, true))).toEqual([]);
    expect(guessTags(m("dense-7b", 7e9, false))).toEqual(["General"]);
    expect(guessTags(m("decoder-test", 3e9))).toEqual(["General"]); // "decoder" is not code
    expect(guessTags(m("starcoder2-15b", 3e9))).toEqual(["Coding"]);
  });

  it("fit() limits: 65% good, 90% tight, else too big", () => {
    const ram = 34195333120; // this PC, 32 GB
    expect(fit(18.6e9, ram).level).toBe("good"); // Qwen3 30B-A3B Q4_K_M, about 59%
    expect(fit(0.65 * ram - 1.5e9, ram).level).toBe("good");
    expect(fit(0.65 * ram - 1.5e9 + 1, ram).level).toBe("tight");
    expect(fit(0.9 * ram - 1.5e9 + 1, ram).level).toBe("big");
    expect(fit(35.2e9, ram).text).toBe("Too big for this PC. Needs about 34 GB of your 32 GB RAM.");
  });

  it("models that fit come first, then small to big, unknown sizes last", () => {
    const gbs = [17, 4.4, 0, 5.2, 1.3, 2.6];
    const order = (ram: number | null) => byFit(gbs, (x) => x * 1e9, ram);
    expect(order(8 * 2 ** 30)).toEqual([1.3, 2.6, 4.4, 5.2, 17, 0]);
    expect(order(null)).toEqual([1.3, 2.6, 4.4, 5.2, 17, 0]);
    expect(gbs[0]).toBe(17); // the list itself is not changed
  });

  it("a custom URL downloads only after a confirm", async () => {
    await openModels();
    fireEvent.change(screen.getByRole("textbox", { name: "File URL" }), { target: { value: "https://example.org/dense.gguf" } });
    fireEvent.click(within(screen.getByRole("region", { name: "Find more models" })).getAllByRole("button", { name: "Download" }).at(-1)!);
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByText(/not MoE/);
    expect(store.calls.some((c) => c.startsWith("download"))).toBe(false);
  });

  it("Chat opens a new chat and loads the model in the background", async () => {
    const list = await openModels();
    fireEvent.click(within(within(list).getByText("Other MoE").closest("li")!).getByRole("button", { name: "Chat" }));
    await waitFor(() => expect(store.calls).toContain("load other"));
    expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Model" }).textContent).toContain("Other MoE");
    // An already loaded model is not loaded again.
    fireEvent.click(await screen.findByRole("button", { name: "Models" }));
    fireEvent.click(within(within(await screen.findByRole("region", { name: "Installed models" })).getByText("Test MoE").closest("li")!).getByRole("button", { name: "Chat" }));
    await screen.findByRole("textbox", { name: "Message" });
    expect(store.calls).not.toContain("load moe");
  });

  it("a small non-MoE model is not called slow and does not ask", async () => {
    Object.assign(store, { dense: true, denseSize: 1.3e9 });
    const list = await openModels();
    const card = within(list).getByText("Dense 30B").closest("li")!;
    expect(within(card).getByText("Not MoE")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Load" }));
    await waitFor(() => expect(store.calls).toContain("load dense"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a big non-MoE model asks once before the first use", async () => {
    store.dense = true;
    const list = await openModels();
    const card = within(list).getByText("Dense 30B").closest("li")!;
    expect(within(card).getByText("Not MoE: slow")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Load" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/can be slow without a graphics card/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Use it anyway" }));
    await waitFor(() => expect(store.calls).toContain("load dense"));
    fireEvent.click(within(card).getByRole("button", { name: "Load" }));
    await waitFor(() => expect(store.calls.filter((c) => c === "load dense").length).toBe(2));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("deleting asks first", () => {
  it("a message: Cancel keeps it, Delete removes it; no question when the setting is off", async () => {
    render(<App />);
    await sendText("Rain?");
    await screen.findByText("Answer number 1");
    const bin = () => fireEvent.click(screen.getAllByRole("button", { name: "Delete message" })[0]);
    bin();
    const dialog = await screen.findByRole("dialog", { name: "Delete your message?" });
    expect(store.msgs.length).toBe(2);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(store.msgs.length).toBe(2);
    bin();
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(store.msgs.length).toBe(1));
    store.prefs = { confirm_delete: false };
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    bin();
    await waitFor(() => expect(store.msgs.length).toBe(0));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a saved key: removed only after the question", async () => {
    store.prefs = { api_key: "hey-abc123" };
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    fireEvent.click(await screen.findByRole("button", { name: "API" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove the API key?" });
    expect(store.calls.some((c) => c.startsWith("set api_key"))).toBe(false);
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(store.calls.some((c) => c.startsWith("set api_key"))).toBe(true));
  });
});
