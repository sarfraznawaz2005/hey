// Every call out of the web view lives here, so tests can mock this one module.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { SseParser } from "./sse";
import type { Chat, ChatPatch, Download, DownloadSource, HfFile, HfInfo, Message, ModelInfo, Peek } from "./types";

export const db = {
  listChats: (query?: string) => invoke<Chat[]>("list_chats", { query: query?.trim() || null }),
  getChat: (id: number) => invoke<[Chat, Message[]] | null>("get_chat", { id }),
  createChat: (chat: Partial<Chat>) =>
    invoke<Chat>("create_chat", { chat: { title: "New chat", model: null, system_prompt: null, params: {}, thinking: null, ...chat } }),
  updateChat: (id: number, patch: ChatPatch) => invoke<void>("update_chat", { id, patch }),
  deleteChat: (id: number) => invoke<void>("delete_chat", { id }),
  /** Starred chats stay. */
  deleteChats: (ids: number[]) => invoke<void>("delete_chats", { ids }),
  saveMessage: (message: Partial<Message> & Pick<Message, "chat_id" | "role" | "content">) =>
    invoke<Message>("save_message", { message: { id: 0, reasoning: null, stats: null, versions: [], active: 0, ...message } }),
  deleteMessage: (id: number) => invoke<void>("delete_message", { id }),
  deleteMessagesAfter: (chatId: number, seq: number) => invoke<void>("delete_messages_after", { chatId, seq }),
};

/** This window ("main" or "quick") and the quick window commands (PLAN 8.2). */
export const win = {
  label: () => getCurrentWindow().label,
  visible: () => getCurrentWindow().isVisible(),
  hide: () => invoke<void>("quick_hide"),
  pin: (on: boolean) => invoke<void>("quick_pin", { on }),
  /** Opens a web link in the user's browser (http and https only). */
  openLink: (url: string) => invoke<void>("open_link", { url }),
  /** The address of a page for the Preview frame. */
  preview: (html: string) => invoke<string>("preview_set", { html }),
  /** Keep the quick window open while a native file dialog has the focus. */
  hold: (on: boolean) => invoke<void>("quick_hold", { on }),
  openFull: (chatId: number) => invoke<void>("open_full", { chatId }),
};

/** Events from the tray (hey://new-chat, hey://open-chat, ...). Resolves to the unsubscribe function. */
/** Voice input (PLAN 16): the desktop app records; whisper-cli turns it into text. */
export type VoiceInfo = { on: boolean; models: { file: string; size: number }[]; model: string | null; devices: string[]; max_secs: number; engine: boolean };
export const voice = {
  info: () => invoke<VoiceInfo>("voice_info"),
  start: () => invoke<void>("voice_start"),
  stop: () => invoke<string>("voice_stop"),
  cancel: () => invoke<void>("voice_cancel"),
};

/** Events for this window. Without the target, listen() also gets the events sent to the other window. */
export const onEvent = <T>(name: string, cb: (payload: T) => void) => listen<T>(name, (e) => cb(e.payload), { target: getCurrentWindow().label });

/** Tools in the desktop app (PLAN 22). The tools run in Rust with the same safety rules as the CLI. */
export type ToolAsk = { id: number; chat_id: number; text: string; question: string; always: string | null };
export type Attachment = { name: string; kind: "text" | "image"; content: string; url?: string; /** The text read from an image or a scanned PDF. */ ocr?: string; /** For the user: not all pages were read. */ note?: string | null };

const MAX_SIDE = 1568;
/** Scales a big image down before it is saved: fewer image tokens, faster on a CPU. */
async function shrink(f: File): Promise<Blob> {
  if (!f.type.startsWith("image/") || f.type === "image/gif") return f;
  const bmp = await createImageBitmap(f).catch(() => null);
  const k = bmp ? MAX_SIDE / Math.max(bmp.width, bmp.height) : 1;
  if (!bmp || k >= 1) return f;
  const c = new OffscreenCanvas(Math.round(bmp.width * k), Math.round(bmp.height * k));
  c.getContext("2d")!.drawImage(bmp, 0, 0, c.width, c.height);
  return c.convertToBlob({ type: f.type === "image/png" ? "image/png" : "image/jpeg", quality: 0.9 });
}

/** Text files become a text block, images a saved copy and a link (PLAN 25).
 *  `ocr` = the model cannot see: an image becomes the text in it (PLAN 33), read at full size. */
export async function attachFile(f: File, ocr = false): Promise<Attachment> {
  const blob = ocr ? f : await shrink(f);
  const name = blob === f ? f.name : f.name.replace(/\.\w+$/, "") + (blob.type === "image/png" ? ".png" : ".jpg");
  const r = await invoke<{ kind: "text" | "image"; content: string; ocr?: string; note?: string | null }>("attach", new Uint8Array(await blob.arrayBuffer()), { headers: { name: encodeURIComponent(name), ...(ocr && { ocr: "1" }) } });
  return { name: f.name, ...r, url: r.kind === "image" ? URL.createObjectURL(blob) : undefined };
}

/** Stops reading a scanned PDF; the pages so far are attached. `hey://attach-page` {page, pages} shows where it is. */
export const stopAttach = () => invoke<void>("attach_stop");

/** The formula reader (PLAN 64): an extra download of three files, for maths in pictures when the model cannot see. */
export const FORMULA_FILES = ["pix2text-mfd-1.5.onnx", "encoder_model.onnx", "decoder_model.onnx"];
export const formulasReady = () => invoke<boolean>("formulas_ready");
/** Search by meaning in long files (PLAN 66), an extra download of one file. */
export const searchReady = () => invoke<boolean>("search_ready");

/** Settings pages (PLAN 8.4). `set` takes the same words as `hey config set`; it returns the keys that need an engine restart. */
export type SystemState = { path: boolean; cli_dir: string; login: "on" | "off" | "moved"; background: "on" | "off" | "moved"; stale: string[] };
export type Prefs = Record<string, unknown> & { system: SystemState; hf_token: boolean; paths: { data: string; logs: string; app: string; images: string; taesd: string | null }; version: string };
export type ChatBackup = { dir: string; last: number | null; error: string | null };
/** `made` in Unix ms. `undo`: Hey made it just before a restore. */
export type BackupFile = { path: string; made: number; bytes: number; settings: boolean; undo: boolean };
export const prefs = {
  get: () => invoke<Prefs>("settings_get"),
  set: (key: string, value: string) => invoke<string[]>("settings_set", { key, value }),
  system: (what: "path" | "login" | "background", on: boolean) => invoke<SystemState>("system_set", { what, on }),
  /** The Hey folder moved: PATH and start at login point here again. */
  systemFix: () => invoke<void>("system_fix"),
  /** Before deleting Hey. Hey quits. */
  cleanup: (deleteData: boolean) => invoke<void>("cleanup", { delete: deleteData }),
  newKey: () => invoke<string>("api_key_new"),
  hfToken: (token: string | null) => invoke<void>("hf_token_set", { token }),
  /** The port can be another one after it. */
  restartEngine: () => invoke<void>("restart_engine").then(connect),
  openDir: (which: "logs" | "data" | "backups" | "images" | "image_models" | "voice_models") => invoke<void>("open_dir", { which }),
  /** The chat backups: makes today's first if it is missing. `last` in Unix ms. */
  backup: () => invoke<ChatBackup>("chat_backup"),
  backups: () => invoke<BackupFile[]>("backup_list"),
  pickBackup: () => invoke<string | null>("pick_backup"),
  /** Hey then loads both windows again. */
  restoreBackup: (path: string) => invoke<void>("backup_restore", { path }),
  pickFolder: () => invoke<string | null>("pick_folder"),
  pcInfo: () => invoke<{ cpu: string; threads: number; ram_total: number; ram_free: number; disk_free: number | null; models_dir: string }>("pc_info"),
};

/** App updates (PLAN 43). `state` is empty when nothing runs. */
export type AppUpdateInfo = { found: { version: string; notes: string; size: number } | null; state: "" | "downloading" | "waiting" | "closing"; done: number; error: string | null };
export const appUpdate = {
  info: () => invoke<AppUpdateInfo>("update_info"),
  check: () => invoke<AppUpdateInfo>("update_check"),
  install: () => invoke<AppUpdateInfo>("update_install"),
};

export const tools = {
  info: () => invoke<{ on: boolean; web: boolean; schemas: unknown[]; note: string; web_schemas: unknown[]; web_note: string }>("tools_info"),
  set: (on: boolean) => invoke<void>("tools_set", { on }),
  setWeb: (on: boolean) => invoke<void>("web_set", { on }),
  call: (chatId: number, name: string, args: string, webOnly: boolean) =>
    invoke<{ text: string; bad_args: boolean; summary: string; ms: number }>("tool_call", { chatId, name, args, webOnly }),
  answer: (id: number, answer: "yes" | "no" | "always") => invoke<void>("tool_answer", { id, answer }),
  /** Ends the tool that runs now in this chat. */
  stop: (chatId: number) => invoke<void>("tool_stop", { chatId }),
  openFolder: () => invoke<void>("open_workspace"),
};

/** Opens a Save dialog and writes the file. Resolves to the saved path, or null when cancelled. */
export const saveFile = (name: string, text: string) => invoke<string | null>("export_file", { name, text });
/** Save as for a picture in the pictures folder. Returns the saved path, or null when cancelled. */
export const savePicture = (file: string) => invoke<string | null>("save_picture", { file });

export class ApiError extends Error {
  constructor(message: string, public status = 0, public code = "", public param: string | null = null) {
    super(message);
  }
}

type EngineInfo = { base: string; key: string | null; ready: boolean };
let engine: EngineInfo | null = null;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

let connecting: Promise<EngineInfo> | null = null;
/** Finds the engine, starting it if needed, and waits for it. Called before each send. All callers
 *  share one search: the pages ask again every few seconds. */
export const connect = () => (connecting ??= find().finally(() => { connecting = null; }));

async function find(): Promise<EngineInfo> {
  const until = Date.now() + 30_000;
  while (Date.now() < until) {
    const info = await invoke<EngineInfo>("engine_info");
    if (info.ready) return (engine = info);
    await sleep(250);
  }
  throw new ApiError("The Hey engine did not start in 30 s. See the engine log in %LOCALAPPDATA%\\Hey\\logs.");
}

function headers(): Record<string, string> {
  const h: Record<string, string> = { "content-type": "application/json", "x-hey-client": "desktop" };
  if (engine?.key) h.authorization = `Bearer ${engine.key}`;
  return h;
}

async function toError(r: Response): Promise<ApiError> {
  const text = await r.text();
  try {
    const e = JSON.parse(text).error;
    return new ApiError(e.message, r.status, e.code, e.param ?? null);
  } catch {
    return new ApiError(text || `The engine answered with HTTP ${r.status}.`, r.status);
  }
}

async function get<T>(path: string): Promise<T> {
  if (!engine) await connect();
  const r = await fetch(`${engine!.base}${path}`, { headers: headers() });
  if (!r.ok) throw await toError(r);
  return r.json();
}

async function post<T>(path: string, body: object): Promise<T> {
  if (!engine) await connect();
  const r = await fetch(`${engine!.base}${path}`, { method: "POST", headers: headers(), body: JSON.stringify(body) });
  if (!r.ok) throw await toError(r);
  return r.json();
}

const allModels = async () => (await get<{ data: (ModelInfo & { type?: string })[] }>("/v1/models")).data;
/** Chat models. Image models come from `images.models`. */
export const listModels = async () => (await allModels()).filter((m) => m.type !== "image");

/** Pictures (PLAN 15.2). The engine runs sd-server; a job is polled for its progress. */
export type ImageModel = { id: string; size_bytes: number; status: { value: string }; default: boolean };
export type ImageAsk = { prompt: string; negative: string; width: number; height: number; steps: number; seed: number; n: number; model: string };
export type ImageJob = {
  id: string;
  status: "queued" | "generating" | "completed" | "failed" | "cancelled";
  ask: ImageAsk;
  progress: { stage?: string; completed?: number | null; total?: number | null; unit?: string | null; elapsed_ms?: number } | null;
  files: string[];
  error: string | null;
  seconds: number | null;
};
const pictures = new Map<string, Promise<string>>();
export const images = {
  models: async () => (await allModels()).filter((m) => m.type === "image") as unknown as ImageModel[],
  start: (body: { prompt: string; size?: string; n?: number; seed?: number; steps?: number; hey_load_anyway?: boolean }) => post<{ id: string }>("/hey/images", body),
  job: (id: string) => get<ImageJob>(`/hey/images/${id}`),
  cancel: (id: string) => post(`/hey/images/${id}/cancel`, {}),
  blob: async (file: string) => {
    if (!engine) await connect();
    const r = await fetch(`${engine!.base}/hey/images/file/${encodeURIComponent(file)}`, { headers: headers() });
    if (!r.ok) throw await toError(r);
    return r.blob();
  },
  /** A saved picture (file name in the pictures folder) as a blob URL: the window loads no http images. */
  url: (file: string) => {
    if (!pictures.has(file)) {
      const p = (async () => {
        return URL.createObjectURL(await images.blob(file));
      })();
      p.catch(() => pictures.delete(file));
      pictures.set(file, p);
    }
    return pictures.get(file)!;
  },
};
export const engineStatus = () => get<{ port: number; wanted_port: number; port_user: string | null; loaded: string[]; loading: string[]; models_dir: string; gpu?: string | null; card?: { name: string; good: boolean } | null; online?: boolean; ram: { total_bytes: number; free_bytes: number; models_bytes: number } }>("/hey/status");

/** Models page and downloads (PLAN 7.4-7.6). */
export const models = {
  /** A 1-token answer loads the model (the same way the tray menu does). */
  load: (id: string) => post("/v1/chat/completions", { model: id, messages: [{ role: "user", content: "hi" }], max_tokens: 1, stream: false }),
  /** Reads this request in the background (and loads the model), so the real one starts sooner (PLAN 35). */
  /** Asks for the engine first: after the idle time it stops by itself, and only this starts it again (PLAN 84). */
  readAhead: (body: object) => connect().then(() => post("/v1/chat/completions", { ...body, hey_read_ahead: true, stream: false })),
  unload: () => post("/hey/unload", {}),
  /** What models have read and Hey keeps on disk, in bytes. */
  readTexts: async () => (await get<{ bytes: number }>("/hey/read-texts")).bytes + (await invoke<number>("window_cache", { clear: false })),
  /** Unloads the model first. Refused while an answer runs. */
  deleteReadTexts: async () => (await post<{ bytes: number }>("/hey/read-texts/delete", {})).bytes + (await invoke<number>("window_cache", { clear: true })),
  rename: (id: string, display_name: string | null) => post("/hey/models/update", { id, display_name }),
  setDefault: (id: string, default_for: "cli" | "api") => post("/hey/models/update", { id, default_for }),
  /** ctx null = the default context again. A changed ctx reloads a loaded model. */
  setCtx: (id: string, ctx: number | null) => post("/hey/models/update", { id, ctx }) as Promise<{ reloaded?: boolean }>,
  setParams: (id: string, params: Record<string, number>) => post("/hey/models/update", { id, params }),
  /** permanent: only after the user confirmed that the file is too big for the Recycle Bin. */
  remove: (id: string, permanent = false) => post("/hey/models/delete", { id, permanent }),
  showInFolder: (rel: string) => invoke<void>("show_in_folder", { rel }),
  downloads: async () => (await get<{ downloads: Download[] }>("/hey/downloads")).downloads,
  peek: (src: DownloadSource) => post<Peek>("/hey/downloads/peek", src),
  download: (src: DownloadSource) => post<Download>("/hey/downloads", src),
  control: (id: string, action: "pause" | "resume" | "cancel", keep_part = false) => post<Download>("/hey/downloads/action", { id, action, keep_part }),
  hfFiles: async (repo: string) => (await get<{ files: HfFile[] }>(`/hey/hf/files?repo=${encodeURIComponent(repo)}`)).files,
  hfRepo: (repo: string) => get<{ files: HfFile[]; info: HfInfo }>(`/hey/hf/files?repo=${encodeURIComponent(repo)}`),
  hfSearch: async (q: string) => (await get<{ repos: { id: string; downloads: number; likes: number; known?: boolean | null; params?: number | null; created?: string | null }[] }>(`/hey/hf/search?q=${encodeURIComponent(q)}`)).repos,
};

/** Engine builds (PLAN 9): "llama" writes answers, "sd" draws pictures. */
export type EngineKind = "llama" | "sd";
export type EngineBuild = { now: string | null; bundled: string; fast: boolean; builds: string[]; custom: string | null; newest: { tag: string; size: number } | null; newer: boolean };
export type EngineBuilds = Record<EngineKind, EngineBuild> & { job: { kind: EngineKind; tag: string; state: "downloading" | "testing" | "done" | "failed"; done: number; size: number; error: string | null } | null };
/** The speed test of both chat engines. `read` and `write`: tokens per second of each run, [Hey, llama.cpp]. */
export type Compare = { state: "running" | "done" | "stopped" | "failed"; model: string; llama: string; done: number; total: number; read: [number[], number[]]; write: [number[], number[]]; read_faster: "hey" | "llama" | null; write_faster: "hey" | "llama" | null; equal: boolean; error: string | null };
export const engines = {
  compared: () => get<Compare | null>("/hey/engine/compare"),
  compare: () => post<Compare>("/hey/engine/compare", {}),
  compareStop: () => post<Compare>("/hey/engine/compare/stop", {}),
  info: () => get<EngineBuilds>("/hey/engine"),
  check: () => post<EngineBuilds>("/hey/engine/check", {}),
  update: (kind: EngineKind) => post<EngineBuilds>("/hey/engine/update", { kind }),
  pick: (kind: EngineKind, build: string | null) => post<EngineBuilds>("/hey/engine/pick", { kind, build }),
};

/** llama-server's report while it reads. `cache` = known already, `time_ms` = since this read started. */
export type ReadProgress = { total: number; cache: number; processed: number; time_ms: number };

export type StreamEvent =
  | { type: "content"; text: string }
  | { type: "reasoning"; text: string }
  | { type: "notice"; text: string }
  | { type: "warning"; text: string }
  | { type: "progress"; p: ReadProgress }
  | { type: "finish"; reason: string }
  | { type: "tool_call"; index: number; id?: string; name?: string; args?: string }
  | { type: "usage"; usage: Record<string, number> }
  | { type: "timings"; timings: Record<string, number> };

/** Streams one chat completion. Throws ApiError for engine errors, also ones sent mid-stream. */
export async function* chatStream(body: object, signal: AbortSignal): AsyncGenerator<StreamEvent> {
  await connect();
  const r = await fetch(`${engine!.base}/v1/chat/completions`, {
    method: "POST",
    headers: headers(),
    body: JSON.stringify({ ...body, stream: true, stream_options: { include_usage: true } }),
    signal,
  });
  if (!r.ok) throw await toError(r);
  const warn = r.headers.get("x-hey-warning");
  if (warn) for (const w of warn.split(" | ")) yield { type: "warning", text: w };
  const reader = r.body!.pipeThrough(new TextDecoderStream()).getReader();
  const sse = new SseParser();
  // The caller may leave in the middle (PLAN 69): then the engine must stop writing, or the next request waits for it.
  try {
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    for (const ev of sse.push(value)) {
      if (ev.type === "comment") {
        if (ev.text?.startsWith("warning: ")) yield { type: "warning", text: ev.text.slice(9) };
        else if (ev.text?.startsWith("progress ")) yield { type: "progress", p: JSON.parse(ev.text.slice(9)) };
        else if (ev.text) yield { type: "notice", text: ev.text };
        continue;
      }
      if (ev.data === "[DONE]") return;
      const v = JSON.parse(ev.data);
      if (v.error) throw new ApiError(v.error.message, v.error.status ?? 500, v.error.code ?? "", v.error.param ?? null);
      if (v.prompt_progress) yield { type: "progress", p: v.prompt_progress };
      const c = v.choices?.[0];
      if (c?.delta?.reasoning_content) yield { type: "reasoning", text: c.delta.reasoning_content };
      if (c?.delta?.content) yield { type: "content", text: c.delta.content };
      for (const t of c?.delta?.tool_calls ?? []) yield { type: "tool_call", index: t.index ?? 0, id: t.id, name: t.function?.name, args: t.function?.arguments };
      if (c?.finish_reason) yield { type: "finish", reason: c.finish_reason };
      if (v.usage) yield { type: "usage", usage: v.usage };
      if (v.timings) yield { type: "timings", timings: v.timings };
    }
  }
  } finally {
    reader.cancel().catch(() => {});
  }
}
