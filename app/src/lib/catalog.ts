// Suggested models (PLAN 7.5). MoE models; `dense` marks a small one that is not. Repos and files were checked with the Hugging Face
// tree API on 2026-12-22 (TASK-030). Size and SHA-256 are never written here: the engine reads them
// live from Hugging Face before each download.
import type { DownloadSource, ModelInfo, Params } from "./types";

export type CatalogEntry = {
  /** Short name: family + total parameters + variant. Installed copies get it as their display name. */
  name: string;
  /** The maker's name, shown small under the short name. */
  official: string;
  /** The month the maker published it (for a changed copy: the month of the original). */
  date: string;
  repo: string;
  file: string;
  /** Vision models: the image reader file. Both files go into `folder` (PLAN 7.1). */
  mmproj?: string;
  folder?: string;
  /** What the model is good at. Colors: TAG_COLORS in ModelsPage.tsx. */
  tags: string[];
  uncensored?: boolean;
  /** Not MoE. Only for models that are small enough to be fast (`slowDense`). */
  dense?: boolean;
  /** Not suggested any more. The entry stays: people who have the model keep its name, tags and recommended settings. */
  old?: boolean;
  /** The maker's recommended sampler values (model card or generation_config.json). */
  params?: Params;
  notes: string;
};

export const UNCENSORED_NOTE = "This model does not refuse harmful requests. You are responsible for its use.";

const QWEN3: Params = { temperature: 0.7, top_p: 0.8, top_k: 20, min_p: 0 };

export const CATALOG: CatalogEntry[] = [
  {
    name: "Granite Tiny 7B",
    official: "Granite 4.0 H-Tiny",
    date: "2025-10",
    repo: "ibm-granite/granite-4.0-h-tiny-GGUF",
    file: "granite-4.0-h-tiny-Q4_K_M.gguf",
    tags: ["Tested", "General", "Fastest"],
    notes: "IBM. The smallest and fastest. Good for quick questions.",
  },
  {
    name: "Qwen3 30B",
    official: "Qwen3 30B-A3B",
    date: "2025-04",
    repo: "Qwen/Qwen3-30B-A3B-GGUF",
    file: "Qwen3-30B-A3B-Q4_K_M.gguf",
    tags: ["Tested", "General", "Thinking"],
    old: true,
    params: QWEN3,
    notes: "Alibaba Qwen. Strong all-round model. With thinking on, the maker suggests temperature 0.6 and top-p 0.95.",
  },
  {
    name: "Nemotron 30B",
    official: "Nemotron Cascade 3 30B-A3B",
    date: "2026-12",
    repo: "mradermacher/Nemotron-Labs-Cascade-3-30B-A3B-i1-GGUF",
    file: "Nemotron-Labs-Cascade-3-30B-A3B.i1-IQ4_XS.gguf",
    tags: ["Tested", "Coding", "Thinking"],
    params: { temperature: 1.0, top_p: 0.95 },
    notes: "NVIDIA. Good at code and reasoning.",
  },
  {
    name: "Qwen3 Vision 30B",
    official: "Qwen3-VL 30B-A3B (reads images)",
    date: "2025-10",
    repo: "Qwen/Qwen3-VL-30B-A3B-Instruct-GGUF",
    file: "Qwen3VL-30B-A3B-Instruct-Q4_K_M.gguf",
    mmproj: "mmproj-Qwen3VL-30B-A3B-Instruct-Q8_0.gguf",
    folder: "Qwen3-VL-30B-A3B-Instruct",
    old: true,
    tags: ["Vision", "General"],
    params: QWEN3,
    notes: "Alibaba Qwen. Reads pictures you attach. Hey downloads the model and its image reader file.",
  },
  {
    // Files checked 2026-12-23 (10.5 GB + 0.6 GB). llama.cpp b13526 does not split its thinking marks from the answer.
    name: "Kimi Vision 16B",
    official: "Kimi-VL A3B Thinking 2506 (reads images)",
    date: "2025-06",
    repo: "ggml-org/Kimi-VL-A3B-Thinking-2506-GGUF",
    file: "Kimi-VL-A3B-Thinking-2506-Q4_K_M.gguf",
    mmproj: "mmproj-Kimi-VL-A3B-Thinking-2506-Q8_0.gguf",
    folder: "Kimi-VL-A3B-Thinking-2506",
    tags: ["Vision", "General"],
    params: { temperature: 0.8 },
    notes: "Moonshot AI. Reads pictures and needs less RAM than the big models. It writes its thinking inside the answer.",
  },
  {
    name: "Granite Tiny 7B Uncensored",
    official: "Huihui Granite 4.0 H-Tiny abliterated",
    date: "2025-10",
    repo: "mradermacher/Huihui-granite-4.0-h-tiny-abliterated-i1-GGUF",
    file: "Huihui-granite-4.0-h-tiny-abliterated.i1-IQ4_XS.gguf",
    tags: ["General", "Fastest"],
    uncensored: true,
    notes: "Granite 4.0 H-Tiny with the refusals removed.",
  },
  {
    name: "GPT-OSS 20B Uncensored",
    official: "Huihui gpt-oss-20b abliterated",
    date: "2025-08",
    repo: "bartowski/huihui-ai_Huihui-gpt-oss-20b-BF16-abliterated-GGUF",
    file: "huihui-ai_Huihui-gpt-oss-20b-BF16-abliterated-Q4_K_M.gguf",
    tags: ["General", "Thinking"],
    uncensored: true,
    notes: "OpenAI gpt-oss-20b with the refusals removed. Thinking has low, medium and high effort.",
  },
  {
    name: "Qwen3 30B Uncensored",
    official: "Huihui Qwen3 30B-A3B-2507 abliterated",
    date: "2025-07",
    repo: "mradermacher/Huihui-Qwen3-30B-A3B-Instruct-2507-abliterated-i1-GGUF",
    file: "Huihui-Qwen3-30B-A3B-Instruct-2507-abliterated.i1-IQ4_XS.gguf",
    tags: ["General"],
    uncensored: true,
    params: QWEN3,
    notes: "Qwen3 30B-A3B Instruct 2507 with the refusals removed.",
  },
  {
    name: "Nemotron 30B Uncensored",
    official: "Nemotron Cascade 3 abliterated",
    date: "2026-12",
    repo: "BoldingBuilds/Nemotron-Labs-Cascade-3-30B-A3B-Abliterated-GGUF",
    file: "Cascade3-30B-A3B-Abliterated-IQ4_NL.gguf",
    tags: ["Coding", "Thinking", "Small uploader"],
    uncensored: true,
    params: { temperature: 1.0, top_p: 0.95 },
    notes: "Nemotron Cascade 3 with the refusals removed. From a small uploader.",
  },
  // Added 2026-12-22 on user request. Files checked with the Hugging Face tree API; llama.cpp b13526 has lfm2moe and bailingmoe2.
  {
    name: "Liquid 8B",
    official: "LFM2.5 8B-A1B",
    date: "2026-05",
    repo: "unsloth/LFM2.5-8B-A1B-GGUF",
    file: "LFM2.5-8B-A1B-UD-IQ4_XS.gguf",
    tags: ["General", "Thinking", "Tools", "Fastest"],
    params: { temperature: 0.2, top_k: 80, repeat_penalty: 1.05 },
    notes: "Liquid AI. 1.5B active. Good for assistant tasks, in 10 languages.",
  },
  {
    name: "Liquid 8B Coder Uncensored",
    official: "LFM2.5 8B-A1B Hermes Coder abliterated",
    date: "2026-05",
    repo: "mradermacher/LFM2.5-8B-A1B-Hermes-Agentic-Coder-Abliterated-v3-i1-GGUF",
    file: "LFM2.5-8B-A1B-Hermes-Agentic-Coder-Abliterated-v3.i1-IQ4_XS.gguf",
    tags: ["Coding", "Fastest", "Small uploader"],
    uncensored: true,
    notes: "LFM2.5 8B-A1B tuned for code and agent tasks, with the refusals removed.",
  },
  {
    name: "Ling Mini 16B Uncensored",
    official: "Huihui Ling-mini 2.0 abliterated",
    date: "2025-09",
    repo: "mradermacher/Huihui-Ling-mini-2.0-abliterated-i1-GGUF",
    file: "Huihui-Ling-mini-2.0-abliterated.i1-IQ4_XS.gguf",
    tags: ["General", "Fastest"],
    uncensored: true,
    notes: "inclusionAI Ling-mini 2.0 (16B, about 1.4B active) with the refusals removed.",
  },
  {
    name: "Liquid 24B Uncensored",
    official: "LFM2.5 24B-A2B Uncensored",
    date: "2026-10",
    repo: "AtomicChat/LFM2.5-24B-A2B-Uncensored-GGUF",
    file: "LFM2.5-24B-A2B-Uncensored-AD-IQ4_XS.gguf",
    tags: ["General", "Small uploader"],
    uncensored: true,
    notes: "Liquid AI LFM2.5 24B-A2B with the refusals removed. Bigger and smarter than the 8B, still fast.",
  },
  // Small models for PCs with 8 GB RAM, added 2026-12-23 on user request. Files and their MoE header fields checked on Hugging Face.
  {
    name: "Ling Tiny 8B",
    official: "Ling 3.0 Tiny",
    date: "2026-08",
    repo: "bartowski/Ling-3.0-tiny-GGUF",
    file: "Ling-3.0-tiny-IQ4_XS.gguf",
    tags: ["Tested", "General", "Coding", "Thinking", "Tools", "Fastest"],
    params: { temperature: 1.0, top_p: 0.95, top_k: 20 },
    notes: "inclusionAI. 1.3B active. Good all-round, also for code and math.",
  },
  {
    name: "SmallThinker 4B",
    official: "SmallThinker 4B-A0.6B",
    date: "2025-07",
    repo: "bartowski/PowerInfer_SmallThinker-4BA0.6B-Instruct-GGUF",
    file: "PowerInfer_SmallThinker-4BA0.6B-Instruct-Q4_K_M.gguf",
    tags: ["General", "Tools", "Fastest"],
    notes: "PowerInfer. 0.6B active. Made for PCs with little RAM and no graphics card.",
  },
  {
    name: "Ling Tiny 8B Uncensored",
    official: "Ling 3.0 Tiny Uncensored",
    date: "2026-08",
    repo: "mradermacher/Ling-3.0-tiny-Uncensored-i1-GGUF",
    file: "Ling-3.0-tiny-Uncensored.i1-IQ4_XS.gguf",
    tags: ["General", "Thinking", "Tools", "Fastest"],
    uncensored: true,
    params: { temperature: 1.0, top_p: 0.95, top_k: 20 },
    notes: "Ling 3.0 Tiny with the refusals removed.",
  },
  {
    name: "Qwen3.5 2B Uncensored",
    official: "Qwen3.5 2B MoE-A1.3B abliterated",
    date: "2026-03",
    repo: "mradermacher/Qwen3.5-2B-MoE-A1.3B-abliterated-i1-GGUF",
    file: "Qwen3.5-2B-MoE-A1.3B-abliterated.i1-Q4_K_M.gguf",
    tags: ["General", "Tools", "Fastest", "Small uploader"],
    uncensored: true,
    notes: "For very small PCs. Keep thinking off, and do not trust its facts. A user made the MoE version, not Qwen.",
  },
  {
    // Tested 2026-12-26 on an i5-8250U: writes 15 tokens per second, 1.75 GB RAM.
    name: "Liquid Vision 2B",
    official: "LFM3-VL 2B (reads images)",
    date: "2026-10",
    repo: "LiquidAI/LFM3-VL-2B-GGUF",
    file: "LFM3-VL-2B-Q4_K_M.gguf",
    mmproj: "mmproj-LFM3-VL-2B-Q8_0.gguf",
    folder: "LFM3-VL-2B",
    tags: ["Tested", "Vision", "General", "Thinking", "Tools"],
    dense: true,
    params: { temperature: 0.1, top_p: 1, top_k: 50, min_p: 0, repeat_penalty: 1.1 },
    notes: "Liquid AI. Reads pictures you attach and needs less than 2 GB of RAM.",
  },
  // Added 2026-12-26 on user request, not run in Hey yet. The start of each file says MoE, and llama.cpp b13526 knows the types.
  {
    name: "GPT-OSS 20B",
    official: "OpenAI gpt-oss-20b",
    date: "2025-08",
    repo: "unsloth/gpt-oss-20b-GGUF",
    file: "gpt-oss-20b-Q4_K_M.gguf",
    tags: ["General", "Thinking", "Tools"],
    notes: "OpenAI. Good at reasoning. Thinking has low, medium and high effort.",
  },
  {
    name: "Gemma 4 26B",
    official: "Gemma 4 26B-A4B (reads images)",
    date: "2026-04",
    repo: "google/gemma-4-26B-A4B-it-qat-q4_0-gguf",
    file: "gemma-4-26B_q4_0-it.gguf",
    mmproj: "gemma-4-26B-it-mmproj.gguf",
    folder: "gemma-4-26B-A4B-it-qat",
    tags: ["Vision", "General", "Thinking", "Tools"],
    params: { temperature: 1.0, top_p: 0.95, top_k: 64 },
    notes: "Google. Reads pictures you attach. Google trained it for this small file size.",
  },
  {
    name: "GLM 4.7 Flash",
    official: "GLM 4.7 Flash 30B-A3B",
    date: "2026-01",
    repo: "unsloth/GLM-4.7-Flash-GGUF",
    file: "GLM-4.7-Flash-Q3_K_M.gguf",
    tags: ["Coding", "General", "Thinking", "Tools"],
    params: { temperature: 1.0, top_p: 0.95, min_p: 0.01, repeat_penalty: 1.0 },
    notes: "Z.ai. Made for code and agent tasks.",
  },
  {
    name: "DeepSeek Lite 16B",
    official: "DeepSeek V2 Lite Chat",
    date: "2024-05",
    repo: "mradermacher/DeepSeek-V2-Lite-Chat-GGUF",
    file: "DeepSeek-V2-Lite-Chat.Q4_K_M.gguf",
    tags: ["General"],
    params: { temperature: 0.3, top_p: 0.95 },
    notes: "DeepSeek. An older model without thinking and tools. Newer models know more.",
  },
  // Qwen4-35B-A3B abliterated: not available yet. No clean file was found, and its Q4 file (35 GB) is bigger than 32 GB RAM (TASK-030).
  // Qwen4 REAP 20B (12.8 GB, half of the experts cut out): tested 2026-12-26, wrong on simple facts, also with the original llama.cpp.
];

/** What the app offers to download. */
export const SUGGESTED = CATALOG.filter((c) => !c.old);

/** The path below the models folder where the entry's main file lands. */
export const catalogPath = (e: CatalogEntry) => (e.folder ? `${e.folder}/${e.file}` : e.file);

/** A model marked as uncensored by the catalog, or named abliterated/uncensored by its file. */
export const isUncensored = (m: ModelInfo) =>
  /abliterated|uncensored/i.test(m.id) || CATALOG.some((c) => c.uncensored && catalogPath(c) === m.file);

/** Picture models (PLAN 15.2). Not MoE: stable-diffusion.cpp runs them. `extra` = a small helper file. */
export type ImageEntry = { name: string; official: string; repo: string; file: string; extra?: { repo: string; file: string; folder: string; why: string }; license: string; notes: string };

export const IMAGE_CATALOG: ImageEntry[] = [
  {
    name: "SD-Turbo",
    official: "Stability AI SD-Turbo, q8 GGUF (Green-Sky)",
    repo: "Green-Sky/SD-Turbo-GGUF",
    file: "sd_turbo-f16-q8_0.gguf",
    extra: { repo: "madebyollin/taesd", file: "diffusion_pytorch_model.safetensors", folder: "taesd", why: "TAESD (MIT, 10 MB): finishes each picture in 5 s, not 70 s" },
    license: "Stability AI Community License: free for people and for companies below US$1M yearly revenue.",
    notes: "512x512 pictures in about 20–25 s on a laptop CPU. Uses about 2.5 GB RAM.",
  },
];

/** The files to download: the model, and its image reader if it has one. */
export const sources = (c: Pick<CatalogEntry, "repo" | "file" | "mmproj" | "folder">): DownloadSource[] => [
  { repo: c.repo, file: c.file, folder: c.folder },
  ...(c.mmproj ? [{ repo: c.repo, file: c.mmproj, folder: c.folder }] : []),
];
