import { fileLinks } from "./images";
import type { Chat, Message } from "./types";

const roleName = (r: string) => (r === "user" ? "You" : r === "assistant" ? "Assistant" : "System");

/** `imagesDir`: the pictures folder, so picture links point at the files (PLAN 15.2). */
export function toMarkdown(chat: Chat, msgs: Message[], imagesDir = ""): string {
  const out = [`# ${chat.title}`, ""];
  if (chat.model) out.push(`Model: ${chat.model}`, "");
  if (chat.system_prompt) out.push(`## System`, "", chat.system_prompt, "");
  for (const m of msgs) out.push(`## ${roleName(m.role)}`, "", imagesDir ? fileLinks(m.content, imagesDir) : m.content, "");
  return out.join("\n");
}

export function toText(chat: Chat, msgs: Message[]): string {
  return [chat.title, "", ...msgs.flatMap((m) => [`${roleName(m.role)}:`, m.content, ""])].join("\n");
}

/** Hey JSON: the chat and every message with all kept answer versions. */
export function toJson(chat: Chat, msgs: Message[]): string {
  return JSON.stringify({ hey_export: 1, chat, messages: msgs }, null, 2);
}

/** Reads Hey JSON. Throws a clear message for other files. */
export function parseImport(text: string): { chat: Chat; messages: Message[] } {
  let v: { hey_export?: number; chat?: Chat; messages?: Message[] };
  try {
    v = JSON.parse(text);
  } catch {
    throw new Error("This file is not JSON. Import takes a Hey JSON export.");
  }
  if (v.hey_export !== 1 || !v.chat || !Array.isArray(v.messages)) throw new Error("This JSON is not a Hey chat export.");
  for (const m of v.messages)
    if (!["user", "assistant", "system"].includes(m.role) || typeof m.content !== "string") throw new Error("A message in this file is broken.");
  const chat = { ...v.chat, id: 0, pinned: false };
  return { chat, messages: v.messages.map((m) => ({ ...m, id: 0, chat_id: 0 })) };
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
