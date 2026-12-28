export type Params = Partial<Record<ParamKey, number>> & { reasoning_effort?: "low" | "medium" | "high"; /** Long files: read all of it, not only the parts that fit (PLAN 48). */ read_all?: boolean; /** A model too big for the graphics card: "on" = Run anyway, "off" = Run without GPU (PLAN 90). */ gpu?: "on" | "off" };
export type ParamKey =
  | "temperature" | "top_p" | "top_k" | "min_p"
  | "repeat_penalty" | "presence_penalty" | "frequency_penalty" | "max_tokens";

export type Chat = {
  id: number;
  title: string;
  model: string | null;
  system_prompt: string | null;
  params: Params;
  thinking: boolean | null;
  pinned: boolean;
  /** "app" or "cli" (made with the hey command). */
  source?: string;
  created_at: number;
  updated_at: number;
};

/** One thing the model did before its last text. `thought` = where that thought ends in `reasoning`. */
export type Done = { tool: string } | { text: string } | { thought: number; s: number };

export type Stats = {
  tps?: number;
  tokens?: number;
  seconds?: number;
  prompt_tps?: number;
  prompt_tokens?: number;
  thinking_s?: number;
  /** Thinking was off, but the engine let the model think a few words to choose a tool (Nemotron). */
  tool_thought?: boolean;
  ctx_used?: number;
  finish?: string;
  /** Information from the engine, for example a raised context. */
  note?: string;
  /** Tool steps in this answer (CLI and desktop) and their one-line summaries (desktop). */
  tool_steps?: number;
  tool_minutes?: number;
  tools?: string[];
  /** Thoughts, texts and tool steps in the order they came (PLAN 79). The last text is the message's `content`. */
  flow?: Done[];
  /** The tool calls and (cut) results of this answer as OpenAI messages: the next request shows them to the model. */
  history?: Record<string, unknown>[];
  /** Written after one web search, without opening a page (PLAN 77): "Look deeper" shows. */
  quick?: boolean;
  /** Pictures in this answer (PLAN 15.2): how each was made. */
  images?: { prompt: string; seed: number; steps: number; size: string; model: string; seconds: number | null; files: number }[];
  /** A picture made by a button (variations, new seed, regenerate): where it came from. */
  picture_from?: string;
  /** Why this answer failed. With no text the message exists only for this card, and the model never gets it.
   *  `ram`: "Load anyway" can help. `more`: it failed while it continued. `picture`: what Retry makes again. */
  error?: { message: string; ram?: boolean; card?: boolean; more?: boolean; picture?: { prompt: string; opts: { size?: string; n?: number; seed?: number }; note: string; label: string } };
};

export type Version = { content: string; reasoning: string | null; stats: Stats | null };

export type Message = {
  id: number;
  chat_id: number;
  seq: number;
  role: "user" | "assistant" | "system";
  content: string;
  reasoning: string | null;
  stats: Stats | null;
  versions: Version[];
  active: number;
  created_at: number;
};

export type ModelInfo = {
  id: string;
  display_name: string;
  /** The app whose folder has the file ("LM Studio"). Hey only reads it: no Delete, and `file` is the full path. */
  from?: string | null;
  moe: boolean;
  loaded: boolean;
  status: string;
  context_length: number;
  max_context: number | null;
  kv_bytes_per_token?: number | null;
  own_ctx?: number | null;
  own_params?: Record<string, number>;
  size_bytes: number;
  quant: string | null;
  params: { total: number | null; active: number | null; label: string | null };
  capabilities: { thinking: "none" | "toggle" | "effort" | "always"; tools: boolean; vision: boolean };
  load_estimate_s: number;
  error: string | null;
  arch: string | null;
  /** Path below the models folder, with "/". */
  file: string;
  last_used: number | null;
  median_tps: number | null;
};

export type Download = {
  id: string;
  url: string;
  size: number | null;
  done: number;
  speed: number;
  state: "running" | "paused" | "verifying" | "done" | "failed" | "canceled";
  error: string | null;
  notice: string | null;
  moe: boolean | null;
};

/** A download request: a Hugging Face repo + file, or a URL. */
export type DownloadSource = { repo?: string; url?: string; file?: string; folder?: string; kind?: "image" | "voice" | "formula" | "search" };
export type Peek = { id: string; url: string; size: number | null; moe: boolean | null; installed: boolean; arch?: string | null; /** Can the chosen engine load this type? null = Hey cannot say. */ known?: boolean | null; /** A newer form of a type that the engine knows. */ unsure?: boolean };
/** Facts about a Hugging Face repo. null = not given. */
export type HfInfo = { params: number | null; arch: string | null; context: number | null; moe: boolean; thinking: boolean; tools: boolean; license: string | null; base_model: string | null; updated: string | null; created?: string | null; gated: boolean; downloads: number; likes: number };
export type HfFile = { file: string; size: number; sha256: string | null };

export type ChatPatch = Partial<Pick<Chat, "title" | "model" | "system_prompt" | "params" | "thinking" | "pinned">>;
