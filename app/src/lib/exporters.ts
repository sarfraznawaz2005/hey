import { fileLinks } from "./images";
import { splitThought } from "./think";
import type { Chat, Message } from "./types";

const roleName = (r: string) => (r === "user" ? "You" : r === "assistant" ? "Assistant" : "System");

const textOf = (m: Message) => (m.role === "assistant" ? splitThought(m.content).text : m.content) || (m.stats?.error ? `(No answer: ${m.stats.error.message})` : "");

/** `imagesDir`: the pictures folder, so picture links point at the files (PLAN 15.2). */
export function toMarkdown(chat: Chat, msgs: Message[], imagesDir = ""): string {
  const out = [`# ${chat.title}`, ""];
  if (chat.model) out.push(`Model: ${chat.model}`, "");
  if (chat.system_prompt) out.push(`## System`, "", chat.system_prompt, "");
  for (const m of msgs) out.push(`## ${roleName(m.role)}`, "", imagesDir ? fileLinks(textOf(m), imagesDir) : textOf(m), "");
  return out.join("\n");
}

export function toText(chat: Chat, msgs: Message[]): string {
  return [chat.title, "", ...msgs.flatMap((m) => [`${roleName(m.role)}:`, textOf(m), ""])].join("\n");
}

/** Plain text from markdown, for "Copy as text". */
export function plainText(md: string): string {
  return md
    .replace(/```[^\n]*\n([\s\S]*?)```/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/(\*\*|__)(.*?)\1/g, "$2")
    .replace(/(\*|_)(.*?)\1/g, "$2")
    .replace(/^\s*[-*+]\s+/gm, "• ")
    .replace(/^>\s?/gm, "");
}

export const fileName = (title: string, ext: string) => `${title.replace(/[\\/:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 60) || "chat"}.${ext}`;
