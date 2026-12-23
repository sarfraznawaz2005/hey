export type Params = Partial<Record<ParamKey, number>> & { reasoning_effort?: "low" | "medium" | "high" };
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

export type Stats = {
  tps?: number;
  tokens?: number;
  seconds?: number;
  prompt_tps?: number;
  prompt_tokens?: number;
  thinking_s?: number;
  ctx_used?: number;
  finish?: string;
  /** Tool steps in this answer (CLI and desktop) and their one-line summaries (desktop). */
  tool_steps?: number;
  tools?: string[];
  /** The tool calls and (cut) results of this answer as OpenAI messages: the next request shows them to the model. */
  history?: Record<string, unknown>[];
  /** Pictures in this answer (PLAN 15.2): how each was made. */
  images?: { prompt: string; seed: number; steps: number; size: string; model: string; seconds: number | null; files: number }[];
  /** A picture made by a button (variations, new seed, regenerate): where it came from. */
  picture_from?: string;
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
export type DownloadSource = { repo?: string; url?: string; file?: string; folder?: string; kind?: "image" | "voice" };
export type Peek = { id: string; url: string; size: number | null; moe: boolean | null; installed: boolean };
export type HfFile = { file: string; size: number; sha256: string | null };

export type ChatPatch = Partial<Pick<Chat, "title" | "model" | "system_prompt" | "params" | "thinking" | "pinned">>;
