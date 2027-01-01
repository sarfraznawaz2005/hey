// Pictures in chats (PLAN 15.2): the pure parts. App.tsx runs the jobs.
import type { ImageJob } from "./api";
import { splitThought } from "./think";

/** A picture in a message: `![prompt](hey-image:<file name in the pictures folder>)`. */
const LINK = /!\[([^\]\n]*)\]\(hey-image:([\w.-]+)\)\n?/g;

export type Picture = { file: string; prompt: string };

/** An answer split for display: its pictures and the rest of the text. */
export function splitImages(content: string): { pictures: Picture[]; text: string } {
  const pictures: Picture[] = [];
  const text = content.replace(LINK, (_, prompt: string, file: string) => (pictures.push({ file, prompt }), "")).trim();
  return { pictures, text };
}

/** Markdown links for saved pictures (full paths or names). */
export const pictureLinks = (prompt: string, files: string[]) =>
  files.map((f) => `![${prompt.replace(/[[\]\n]/g, " ").trim()}](hey-image:${f.split(/[\\/]/).pop()})`).join("\n");

/** What the chat model sees of an earlier picture: its prompt, not a link it might copy. */
export const forModel = (content: string) => splitThought(content).text.replace(LINK, (_, prompt: string) => `[picture made by Hey: ${prompt}]\n`).trim();

/** Markdown export: links to the files in the pictures folder. */
export const fileLinks = (content: string, dir: string) =>
  content.replace(LINK, (_, prompt: string, file: string) => `![${prompt}](<file:///${`${dir}\\${file}`.replace(/\\/g, "/")}>)\n`);

export const IMAGE_TOOL = {
  type: "function",
  function: {
    name: "generate_image",
    description: "Make a picture on this PC (Stable Diffusion, about 20 s per picture). Call it only when the user asks for a picture, drawing, photo or image.",
    parameters: {
      type: "object",
      properties: {
        prompt: { type: "string", description: "What the picture shows, in English, as a visual description: subject, style, light, colors." },
        size: { type: "string", enum: ["512x512", "768x512", "512x768"], description: "Width x height. Default 512x512." },
        count: { type: "integer", minimum: 1, maximum: 4, description: "How many pictures. Default 1." },
      },
      required: ["prompt"],
    },
  },
};

export const IMAGE_NOTE =
  "You can make pictures with the generate_image tool. Use it only when the user asks for a picture. " +
  "After it, write one short sentence: the picture already shows in the chat, so do not add links or Markdown images.";

/** "/image a red fox" -> "a red fox". */
export function imageCommand(text: string): string | null {
  const m = /^\/image\s+([\s\S]+)/i.exec(text.trim());
  return m ? m[1].trim() : null;
}

/** A model without tools cannot call generate_image: a plain "draw ..." request makes the picture directly. */
export const wantsPicture = (text: string) =>
  /^(please\s+)?(draw|paint|sketch)\b/i.test(text.trim()) ||
  /^(please\s+)?(make|create|generate|show)\s+(me\s+)?(a|an|some|\d+)?\s*(picture|image|photo|drawing|painting|illustration)s?\b/i.test(text.trim());

/** The prompt in a generate_image call that is still being written ("" = none yet). */
export function promptSoFar(args: string): string {
  const m = /"prompt"\s*:\s*"((?:[^"\\]|\\u[\da-f]{4}|\\[^u])*)/i.exec(args);
  try { return m ? (JSON.parse(`"${m[1]}"`) as string).trim() : ""; } catch { return ""; }
}

/** Arguments of a generate_image call. Bad JSON or no prompt -> an error text for the model. */
export function imageArgs(args: string): { prompt: string; size?: string; n?: number } | string {
  try {
    const a = JSON.parse(args || "{}");
    if (typeof a.prompt !== "string" || !a.prompt.trim()) return "generate_image needs a prompt (text).";
    const n = Number.isInteger(a.count) ? Math.min(4, Math.max(1, a.count)) : undefined;
    // Only the sizes the tool offers: a model asking for 1024x1024 would wait minutes.
    const size = (IMAGE_TOOL.function.parameters.properties.size.enum as string[]).includes(a.size) ? a.size : undefined;
    return { prompt: a.prompt.trim(), size, n };
  } catch {
    return "The generate_image arguments are not valid JSON.";
  }
}

/** sd-server's stage in plain words (like the CLI). With 1 step the drawing shows as "preparing". */
export function stageWords(stage?: string): string {
  if (!stage || stage === "queued" || stage === "waiting") return "Waiting";
  if (stage === "loading") return "Loading the image model";
  if (stage === "vae_decode" || stage === "encoding" || stage === "upscaling") return "Finishing";
  return "Drawing";
}

/** "Drawing · step 1 of 4 · 12 s" and a 0-1 share for the bar (null = unknown). */
export function progressOf(job: ImageJob | null): { line: string; share: number | null } {
  const p = job?.progress ?? null;
  const parts = [stageWords(p?.stage)];
  let share: number | null = null;
  if (p?.unit === "steps" && p.total) {
    parts.push(`step ${p.completed ?? 0} of ${p.total}`);
    share = (p.completed ?? 0) / p.total;
  }
  if (p?.stage === "vae_decode" || p?.stage === "encoding") share = 0.9;
  if (p?.elapsed_ms) parts.push(`${Math.round(p.elapsed_ms / 1000)} s`);
  return { line: parts.join(" · "), share };
}
