import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowUp, Brain, Check, ChevronDown, CircleHelp, ClipboardList, FileText, FolderOpen, Globe, ImagePlus, Key, Languages, Lightbulb, Loader2, Mic, MoreHorizontal, Paperclip, PenLine, Scissors, SlidersHorizontal, Sparkles, SpellCheck, Square, TriangleAlert, Wrench, X } from "lucide-react";
import { attachFile, formulasReady, onEvent, stopAttach, tools, voice, type Attachment, type VoiceInfo } from "../lib/api";
import { clock, insertAt } from "../lib/voice";
import { DropdownMenu } from "radix-ui";
import { Markdown } from "./Markdown";
import { Button, Chip, gb, IconButton, itemCls, menuCls, Modal, MoeTag, Tag, Tip } from "./ui";
import type { ThinkLevel } from "../lib/chat";
import type { ModelInfo } from "../lib/types";
import { cn } from "../lib/cn";
import { slowDense } from "../lib/hf";

const PICKED = "Selected text";
const TRANSLATE = "Translate to";
/** What Hey can do with the selected text of another app (PLAN 80). The number key is the place in this list. */
const ACTIONS: [typeof Brain, string, string][] = [
  [CircleHelp, "Answer", "Answer this text. If it asks a question, answer it. If it is a message to me, write my reply."],
  [Sparkles, "Improve", "Improve this text: make it clear, correct and nice to read. Keep every fact and the language, and add nothing new. Answer only with the new text."],
  [Lightbulb, "Explain", "Explain this text in simple words."],
  [ClipboardList, "Summarize", "Summarize this text in one to three short sentences, in the language of the text. Answer only with the summary."],
  [FileText, "Make Detailed", "Write a longer version of this text, about twice as long. Explain each point more, in the language of the text. Do not invent names, numbers or events. Answer only with the new text."],
  [Key, "List Key Points", "List the key points of this text as short bullet points, in the language of the text."],
  [PenLine, "Autocomplete", "Continue this text from where it ends, in the same language and style, with one short paragraph. Answer only with the new part."],
  [SpellCheck, "Fix Grammar & Spelling", "Correct the grammar and spelling mistakes in this text. Keep every sentence, every detail and the language. Answer only with the corrected text."],
  [Languages, TRANSLATE, ""], // the language comes from the choice next to it
];
/** A formula in the text of a picture. "$5 and $6" is money. */
const FORMULA = /\$+[^$\n]*[\\^_][^$\n]*\$+/;
const LANGUAGES = ["English", "Urdu", "Hindi", "Arabic", "Spanish", "French", "German", "Portuguese", "Italian", "Turkish", "Russian", "Chinese", "Japanese"];
/** The first choice for Translate: the language of Windows, for example "Spanish". With an English Windows: Urdu (user choice). */
const homeLanguage = () => {
  const code = navigator.language.split("-")[0];
  try {
    return (code !== "en" && new Intl.DisplayNames(["en"], { type: "language" }).of(code)) || "Urdu";
  } catch {
    return "Urdu";
  }
};
/** Same format as an attached text file. About 5,000 tokens is the most a small PC reads in a useful time. */
const pickedBlock = (t: string) => `File ${PICKED}:\n\`\`\`\n${t.replaceAll("\r\n", "\n").trim().slice(0, 20_000)}\n\`\`\``;

const kTokens = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));

export function ModelPicker({ models, value, onChange, disabled }: { models: ModelInfo[]; value: string | null; onChange: (id: string) => void; disabled?: boolean }) {
  const cur = models.find((m) => m.id === value);
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild disabled={disabled}>
        <button aria-label="Model" className="inline-flex h-8 max-w-56 min-w-0 items-center gap-1 rounded-lg px-2 text-sm hover:bg-hover disabled:opacity-50">
          {cur && slowDense({ moe: cur.moe, size: cur.size_bytes, tps: cur.median_tps }) && <TriangleAlert size={14} className="text-warn" />}
          <span className="truncate">{cur?.display_name ?? (models.length ? "Pick a model" : "No models")}</span>
          <ChevronDown size={14} className="shrink-0 text-muted" />
        </button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content side="top" align="start" sideOffset={6} className={cn(menuCls, "max-h-96 w-80 overflow-y-auto")}>
          {models.length === 0 && <p className="p-3 text-sm text-muted">No models found. Put .gguf files in the models folder.</p>}
          {models.map((m) => (
            <DropdownMenu.Item
              key={m.id}
              disabled={!!m.error}
              onSelect={() => onChange(m.id)}
              className="flex flex-col gap-1 rounded-lg px-3 py-2 outline-none data-[disabled]:opacity-50 data-[highlighted]:bg-panel"
            >
              <span className="flex items-center gap-2 text-sm font-medium">
                {m.id === value ? <Check size={14} className="text-accent" /> : <span className="w-3.5" />}
                <span className="truncate">{m.display_name}</span>
                {m.loaded && <span className="ml-auto size-2 rounded-full bg-emerald-500" aria-label="loaded" />}
              </span>
              <span className="flex flex-wrap gap-1 pl-5.5">
                {m.params.label && <Chip>{m.params.label}</Chip>}
                <Chip>{gb(m.size_bytes)}</Chip>
                {m.capabilities.thinking !== "none" && <Tag name="Thinking" />}
                {m.capabilities.vision && <Tag name="Vision" />}
                {m.capabilities.tools && <Tag name="Tools" />}
                <MoeTag moe={m.moe} size={m.size_bytes} />
                {m.error && <Chip warn>{m.error}</Chip>}
              </span>
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

type Props = {
  /** The quick window: less used buttons go into one menu; Tools shows as a button only while on. */
  compact: boolean;
  toolsOn: boolean;
  onTools: (on: boolean) => void;
  webOn: boolean;
  /** False: no internet, so web search cannot work now. The saved switch stays. */
  online?: boolean;
  onWeb: (on: boolean) => void;
  /** Short answers, for this chat only. */
  briefOn: boolean;
  onBrief: (on: boolean) => void;
  busy: boolean;
  models: ModelInfo[];
  model: ModelInfo | undefined;
  /** null = the model has no thinking mode. */
  think: ThinkLevel | null;
  ctxUsed: number;
  onSend: (text: string) => void;
  /** A long message that is not sent yet ("" when short: that is read in under a second). */
  onDraft: (text: string) => void;
  chatId: number;
  /** Text the user selected in another app: it becomes an attachment with quick actions. */
  picked: { text: string } | null;
  onStop: () => void;
  onModel: (id: string) => void;
  onThink: (level: ThinkLevel) => void;
  onSettings: () => void;
  /** The mic button with no voice model: open Settings > Voice to get one. */
  /** Opens the settings page where the missing part can be downloaded. */
  onSetup: (page: "Voice" | "Images") => void;
  inputRef: React.RefObject<HTMLTextAreaElement | null>;
};

/** Unsent text and files of each chat (0 = the new chat), kept while Hey runs. */
const drafts = new Map<number, { text: string; files: Attachment[] }>();
/** A new chat can get the number of a deleted one: it must not get its text too. */
export const dropDraft = (chatId: number) => { drafts.delete(chatId); };
/** Files that are being read, by chat. Not in the component: a scan takes minutes, and the user can visit another page. */
let works: { chat: number }[] = [];
/** The last page of a scanned PDF that is read now. */
let lastPage: { page: number; pages: number } | null = null;
/** Messages about read files for a chat that is not on the screen. */
const notes = new Map<number, string>();
const heard = new Set<() => void>();
const tell = () => heard.forEach((f) => f());
/** The selected text that is in the box already: it must not come back after a visit to Settings. */
let taken: object | null = null;

const NO_NET = "No internet connection: web search is off until it is back";

export function Composer({ chatId, compact, toolsOn, onTools, webOn, online = true, onWeb, briefOn, onBrief, busy, models, model, think, ctxUsed, onSend, onDraft, picked, onStop, onModel, onThink, onSettings, onSetup, inputRef }: Props) {
  const [text, setText] = useState(() => drafts.get(chatId)?.text ?? "");
  const [files, setFiles] = useState<Attachment[]>(() => drafts.get(chatId)?.files ?? []);
  const [note, setNote] = useState<string | null>(null);
  /** Files that are being read now for this chat; Send waits for them. */
  const [reading, setReading] = useState(0);
  const [page, setPage] = useState(lastPage);
  const [shown, setShown] = useState<Attachment | null>(null);
  const [tooBig, setTooBig] = useState<string | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const imageInput = useRef<HTMLInputElement>(null);
  const vision = !!model?.capabilities.vision;
  const [formulas, setFormulas] = useState(true);
  const maths = files.some((f) => f.ocr && /[=∫√∑≤≥≠²³]/.test(f.ocr));
  useEffect(() => { if (maths) formulasReady().then(setFormulas, () => {}); }, [maths]);
  const boxOf = useRef(chatId);
  useEffect(() => {
    const look = () => {
      const at = boxOf.current;
      setReading(works.filter((w) => w.chat === at).length);
      setPage(lastPage);
      if (drafts.get(at)?.files.length) setFiles(drafts.get(at)!.files);
      if (notes.has(at)) { setNote(notes.get(at)!); notes.delete(at); }
    };
    heard.add(look);
    look();
    return () => { heard.delete(look); };
  }, [chatId]);
  useLayoutEffect(() => {
    if (boxOf.current === chatId) return;
    boxOf.current = chatId;
    setText(drafts.get(chatId)?.text ?? "");
    setFiles(drafts.get(chatId)?.files ?? []);
    setTooBig(null);
    setNote(null);
  }, [chatId]);
  useEffect(() => {
    if (text || files.length) drafts.set(chatId, { text, files });
    else drafts.delete(chatId);
  }, [text, files]); // eslint-disable-line react-hooks/exhaustive-deps
  // Voice input (PLAN 16): one recording at a time; the text goes in at the cursor, never sent by itself.
  const [vinfo, setVinfo] = useState<VoiceInfo | null>(null);
  const [mic, setMic] = useState<{ state: "rec" | "busy"; secs: number; level: number } | null>(null);
  const micRef = useRef(mic);
  micRef.current = mic;
  useEffect(() => {
    voice.info().then(setVinfo, () => {});
    const subs = [
      onEvent<{ level: number; secs: number }>("hey://voice-level", (p) => setMic((m) => (m?.state === "rec" ? { ...m, ...p } : m))),
      onEvent<{ page: number; pages: number }>("hey://attach-page", (p) => { lastPage = p; tell(); }),
      onEvent("hey://voice-max", () => { if (micRef.current?.state === "rec") stopMic(); }),
    ];
    return () => subs.forEach((p) => p?.then((off) => off()).catch(() => {}));
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const startMic = async () => {
    setNote(null);
    const info = await voice.info().catch(() => vinfo);
    setVinfo(info);
    if (!info?.models.length) return onSetup("Voice");
    try {
      await voice.start();
      setMic({ state: "rec", secs: 0, level: 0 });
    } catch (e) {
      setNote(String(e));
    }
  };
  const stopMic = async () => {
    setMic({ state: "busy", secs: 0, level: 0 });
    try {
      const said = await voice.stop();
      const el = area.current;
      setText((t) => {
        const r = insertAt(t, el?.selectionStart ?? t.length, el?.selectionEnd ?? t.length, said);
        requestAnimationFrame(() => { el?.focus(); el?.setSelectionRange(r.caret, r.caret); });
        return r.value;
      });
      if (!said.trim()) setNote("No speech was heard.");
    } catch (e) {
      setNote(String(e));
    }
    setMic(null);
  };
  const cancelMic = () => { voice.cancel().catch(() => {}); setMic(null); };
  // Esc cancels a recording, before the app's own Esc (stop answer, hide window). The mic has no shortcut (user choice).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && micRef.current?.state === "rec") { e.preventDefault(); e.stopPropagation(); cancelMic(); }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });
  const area = inputRef;
  // The box is off during an answer. After it (done, Stop or error) the cursor comes back, unless the user is in another field.
  const wasBusy = useRef(false);
  useEffect(() => {
    if (wasBusy.current && !busy && (!document.activeElement || document.activeElement === document.body)) area.current?.focus();
    wasBusy.current = busy;
  }, [busy, area]);
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text, area]);
  const add = async (list: FileList | File[]) => {
    setNote(null);
    const at = boxOf.current;
    for (const f of Array.from(list)) {
      // A model that cannot see gets the text in the image (PLAN 33).
      const ocr = f.type.startsWith("image/") && !vision;
      const work = { chat: at };
      works = [...works, work];
      tell();
      try {
        const { note: part, ...a } = await attachFile(f, ocr);
        if (part) notes.set(at, part);
        // Into the draft: the user can be in another chat or on another page now.
        drafts.set(at, { text: drafts.get(at)?.text ?? "", files: [...(drafts.get(at)?.files ?? []), a] });
      } catch (e) {
        notes.set(at, String(e));
      }
      works = works.filter((w) => w !== work);
      lastPage = null;
      tell();
    }
  };
  useEffect(() => {
    if (!picked || picked === taken) return;
    taken = picked;
    setText("");
    setTooBig(null);
    setFiles([{ name: PICKED, kind: "text", content: pickedBlock(picked.text) }]);
  }, [picked]);
  const [lang, setLang] = useState(() => localStorage.getItem("hey.translateTo") ?? homeLanguage());
  const act = (what: string) => { setText(""); setFiles([]); onSend(`${files[0].content}\n\n${what || `Translate this text to ${lang}. Answer only with the translation.`}`); };
  const menu = files.length === 1 && files[0].name === PICKED && !text;
  /** Files without a question: the model then answers a question nobody asked (the hidden date question), so Hey asks for it (PLAN 83). */
  const ask = () => {
    if (text.trim() || !files.length) return text.trim();
    const pics = files.every((f) => f.kind === "image");
    const what = files[0].name === PICKED ? "this text" : files.length > 1 ? (pics ? "these pictures" : "these files") : pics ? "this picture" : "this file";
    return `Explain ${what} in simple words: what it is, and what its main points mean.`;
  };
  const content = (sending = false) => [...files.map((f) => f.content), sending ? ask() : text.trim()].filter(Boolean).join("\n\n");
  useEffect(() => {
    const c = content();
    onDraft(c.length > 300 && !/^\/image\b/i.test(c) ? c : "");
  }, [text, files]); // eslint-disable-line react-hooks/exhaustive-deps
  const send = (anyway = false) => {
    if ((!text.trim() && !files.length) || busy || reading) return;
    const c = content(true);
    // About 4 characters per token; images count as 1k each (PLAN 8.3: warn before sending).
    const need = Math.ceil(files.reduce((n, f) => n + (f.kind === "image" ? 4000 : f.content.length), text.length) / 4);
    if (!anyway && most > 0 && files.length && ctxUsed + need > most) {
      setTooBig(`The attachments need about ${kTokens(need)} tokens, but only ${kTokens(Math.max(0, most - ctxUsed))} of ${kTokens(most)} are free. The model will not see all of it.`);
      return;
    }
    setTooBig(null);
    onSend(c);
    dropDraft(chatId);
    setText("");
    setFiles([]);
  };
  const kind = model?.capabilities.thinking ?? "none";
  const ctx = model?.context_length ?? 0;
  const most = Math.max(ctx, model?.max_context ?? 0); // the engine raises the context up to here (PLAN 45)
  const canTool = !!model?.capabilities.tools;
  const check = (Icon: typeof Brain, label: string, on: boolean, set: (on: boolean) => void, disabled = false) => (
    <DropdownMenu.CheckboxItem key={label} checked={on} onCheckedChange={set} onSelect={(e) => e.preventDefault()} disabled={disabled} className={itemCls}>
      <Icon size={15} className="text-muted" /> <span className="flex-1">{label}</span>
      <DropdownMenu.ItemIndicator><Check size={14} className="text-accent" /></DropdownMenu.ItemIndicator>
    </DropdownMenu.CheckboxItem>
  );
  return (
    <div
      className="rounded-2xl border border-line bg-bg p-2 shadow-soft focus-within:border-accent/50"
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        if (!busy && e.dataTransfer.files.length) add(e.dataTransfer.files);
      }}
    >
      {files.length > 0 && (
        <ul aria-label="Attachments" className="mb-1 flex flex-wrap gap-1.5 px-1">
          {files.map((f, i) => (
            <li key={i} className="flex items-center gap-1.5 rounded-lg border border-line bg-panel py-1 pr-1 pl-1.5 text-xs">
              {f.url ? <img src={f.url} alt="" className="size-8 rounded object-cover" /> : <FileText size={14} className="text-muted" />}
              <span className="max-w-40 truncate">{f.name}</span>
              {f.ocr && <button className="rounded text-accent hover:underline" onClick={() => setShown(f)}>{/\.pdf$/i.test(f.name) ? "Text read from the pages" : "Text read from the image"}</button>}
              <IconButton label={`Remove ${f.name}`} className="size-6" onClick={() => setFiles((x) => x.filter((_, j) => j !== i))}><X size={12} /></IconButton>
            </li>
          ))}
        </ul>
      )}
      {maths && !formulas && (
        <p role="status" className="px-2 pb-1 text-xs text-warn">
          Is there maths in the picture? Powers and fractions can be wrong. <button className="underline" onClick={() => onSetup("Images")}>Get the formula reader</button>
        </p>
      )}
      {menu && (
        <div aria-label="What to do with the text" role="group" className="mb-1 max-h-[55vh] overflow-y-auto px-1 text-sm">
          {ACTIONS.map(([Icon, label, what], i) => (
            <div key={label} className="flex items-center rounded-lg hover:bg-hover">
              <button disabled={busy || !model} aria-keyshortcuts={`${i + 1}`} onClick={() => act(what)} className={cn("flex h-8 min-w-0 items-center gap-2.5 rounded-lg px-2 text-left disabled:opacity-45", label !== TRANSLATE && "flex-1")}>
                <Icon size={15} className="shrink-0 text-muted" /> <span aria-hidden className="w-3 text-muted tabular-nums">{i + 1}</span> <span>{label}</span>
              </button>
              {label === TRANSLATE && (
                <select aria-label="Language" value={lang} onChange={(e) => { setLang(e.target.value); localStorage.setItem("hey.translateTo", e.target.value); }} className="h-8 rounded-lg bg-transparent px-1 hover:bg-hover">
                  {[...new Set([lang, ...LANGUAGES])].map((l) => <option key={l}>{l}</option>)}
                </select>
              )}
            </div>
          ))}
        </div>
      )}
      {reading > 0 && <p role="status" className="flex items-center gap-1.5 px-2 pb-1 text-xs text-muted"><Loader2 size={13} className="animate-spin" /> {page ? <>Reading page {page.page} of {page.pages}… <button className="text-accent underline" onClick={() => { stopAttach().catch(() => {}); }}>Stop and use the pages so far</button></> : "Reading the file…"}</p>}
      <Modal open={!!shown} onOpenChange={() => setShown(null)} title={shown?.name ?? ""}>
        <p className="mb-2 text-sm text-muted">The model gets this text, not the picture of it. Check it for mistakes.</p>
        {FORMULA.test(shown?.ocr ?? "")
          ? <div className="max-h-[60vh] overflow-auto rounded-lg border border-line bg-panel p-3 text-sm"><Markdown text={shown!.ocr!.replace(new RegExp(FORMULA, "g"), (f) => `$$${f.replace(/^\$+|\$+$/g, "")}$$`).replace(/\n/g, "\n\n")} /></div>
          : <pre className="max-h-[60vh] overflow-auto rounded-lg border border-line bg-panel p-3 text-sm whitespace-pre-wrap [tab-size:4]">{shown?.ocr}</pre>}
      </Modal>
      {note && <p role="status" className="px-2 pb-1 text-xs text-danger">{note}</p>}
      {tooBig && (
        <div role="alert" className="mx-1 mb-2 rounded-lg border border-warn/40 bg-warn-soft p-2 text-sm">
          <p>{tooBig}</p>
          <div className="mt-2 flex justify-end gap-2">
            <Button onClick={() => setTooBig(null)}>Cancel</Button>
            <Button variant="primary" onClick={() => send(true)}>Send anyway</Button>
          </div>
        </div>
      )}
      <input ref={fileInput} type="file" multiple hidden data-testid="file-input" onChange={(e) => { if (e.target.files) add(e.target.files); e.target.value = ""; }} />
      <input ref={imageInput} type="file" accept="image/png,image/jpeg,image/webp,image/gif,image/bmp" multiple hidden onChange={(e) => { if (e.target.files) add(e.target.files); e.target.value = ""; }} />
      <textarea
        ref={area}
        aria-label="Message"
        disabled={busy}
        placeholder={busy ? "Please wait, AI is working" : /^\/image\b/i.test(text) ? "Describe the picture" : "Ask anything"}
        value={text}
        rows={1}
        onChange={(e) => setText(e.target.value)}
        onPaste={(e) => {
          if (e.clipboardData.files.length) {
            e.preventDefault();
            add(e.clipboardData.files);
          }
        }}
        onKeyDown={(e) => {
          if (menu && /^[1-9]$/.test(e.key) && !e.ctrlKey && !e.altKey && !e.metaKey) {
            e.preventDefault();
            if (model && !busy && !e.repeat) act(ACTIONS[+e.key - 1][2]);
            return;
          }
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            if (mic?.state === "rec") stopMic(); // Enter stops the recording; the text is not sent
            else if (!mic) send();
          }
        }}
        className="block max-h-60 w-full resize-none bg-transparent disabled:cursor-not-allowed disabled:opacity-60 px-2 py-1.5 outline-none placeholder:text-muted focus-visible:outline-none"
      />
      <div className="mt-1 flex items-center gap-1">
        <ModelPicker models={models} value={model?.id ?? null} onChange={onModel} disabled={busy} />
        {think ? (
          <Tip text="How long the model thinks before it answers. Longer is better for hard questions, but slower.">
            <select aria-label="Thinking" value={think} onChange={(e) => onThink(e.target.value as ThinkLevel)} className={cn("h-8 rounded-lg bg-transparent px-1 text-sm hover:bg-hover", think !== "off" && "text-accent")}>
              {kind === "toggle" && <option value="off">Think: off</option>}
              <option value="low">Think: low</option>
              <option value="medium">Think: medium</option>
              <option value="high">Think: high</option>
            </select>
          </Tip>
        ) : (
          <IconButton label="This model has no thinking mode" disabled><Brain size={16} /></IconButton>
        )}
        <IconButton label="Attach files: text, code, csv, json, pdf, docx (or drop or paste them)" disabled={busy} onClick={() => fileInput.current?.click()}><Paperclip size={16} /></IconButton>
        {!compact && <IconButton label={vision ? "Attach images" : "Attach images: this model gets the text in them"} disabled={busy} onClick={() => imageInput.current?.click()}><ImagePlus size={16} /></IconButton>}
        {!compact && <IconButton
          label={!online ? NO_NET : !model?.capabilities.tools ? "This model cannot search the web" : toolsOn ? "Web search is part of the tools (wrench on)" : webOn ? "Web search on: the model can search the web and read pages" : "Web search off"}
          active={(webOn || toolsOn) && online && !!model?.capabilities.tools}
          disabled={!model?.capabilities.tools || toolsOn || !online}
          aria-pressed={webOn || toolsOn}
          onClick={() => onWeb(!webOn)}
        >
          <Globe size={16} />
        </IconButton>}
        {(!compact || (toolsOn && canTool)) && <IconButton
          label={!model?.capabilities.tools ? "This model cannot use tools" : toolsOn ? "Tools on: the model can use this PC. PowerShell and deletes ask first." : "Tools off"}
          active={toolsOn && !!model?.capabilities.tools}
          disabled={!model?.capabilities.tools}
          aria-pressed={toolsOn}
          onClick={() => onTools(!toolsOn)}
        >
          <Wrench size={16} />
        </IconButton>}
        {!compact && toolsOn && canTool && (
          <IconButton label="Open the tools work folder" onClick={() => tools.openFolder().catch(() => {})}><FolderOpen size={16} /></IconButton>
        )}
        {(!compact || briefOn) && <IconButton
          label={briefOn ? "Short answers on: the model answers in a few sentences. For this chat only." : "Short answers off"}
          active={briefOn}
          aria-pressed={briefOn}
          onClick={() => onBrief(!briefOn)}
        >
          <Scissors size={16} />
        </IconButton>}
        {!compact && <IconButton label="Chat settings (Ctrl+,)" onClick={onSettings}><SlidersHorizontal size={16} /></IconButton>}
        {compact && (
          <DropdownMenu.Root>
            <DropdownMenu.Trigger asChild>
              <button aria-label="More options" title="More options" className="inline-flex size-8 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-hover hover:text-ink"><MoreHorizontal size={16} /></button>
            </DropdownMenu.Trigger>
            <DropdownMenu.Portal>
              <DropdownMenu.Content side="top" align="end" sideOffset={6} className={cn(menuCls, "w-60")}>
                {check(Globe, online ? "Web search" : NO_NET, (webOn || toolsOn) && canTool && online, onWeb, !canTool || toolsOn || !online)}
                {check(Wrench, "Tools (use this PC)", toolsOn && canTool, onTools, !canTool)}
                {check(Scissors, "Short answers", briefOn, onBrief)}
                {toolsOn && canTool && <DropdownMenu.Item className={itemCls} onSelect={() => tools.openFolder().catch(() => {})}><FolderOpen size={15} className="text-muted" /> Open the tools folder</DropdownMenu.Item>}
                <DropdownMenu.Separator className="my-1 h-px bg-line" />
                <DropdownMenu.Item className={itemCls} disabled={busy} onSelect={() => imageInput.current?.click()}><ImagePlus size={15} className="text-muted" /> Attach images</DropdownMenu.Item>
                <DropdownMenu.Item className={itemCls} onSelect={onSettings}><SlidersHorizontal size={15} className="text-muted" /> Chat settings</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu.Portal>
          </DropdownMenu.Root>
        )}
        {ctx > 0 && (
          <Tip text="Context used by this chat (tokens)">
            <span className={cn("ml-1 text-xs whitespace-nowrap tabular-nums", ctxUsed > ctx * 0.9 ? "text-danger" : "text-muted")} data-testid="ctx">
              {kTokens(ctxUsed)} / {kTokens(ctx)}
            </span>
          </Tip>
        )}
        <span className="ml-auto" />
        {vinfo?.on && (
          mic?.state === "busy" ? (
            <span role="status" className="inline-flex h-8 items-center gap-1.5 px-2 text-xs text-muted"><Loader2 size={15} className="animate-spin" /> Transcribing…</span>
          ) : mic ? (
            <span className="inline-flex items-center gap-1.5">
              <IconButton label="Stop recording (Enter)" onClick={stopMic} className="bg-danger text-white hover:bg-danger/85 hover:text-white"><Mic size={16} /></IconButton>
              <span className="text-xs text-danger tabular-nums" data-testid="mic-time">{clock(mic.secs)}</span>
              <span className="h-1.5 w-12 overflow-hidden rounded-full bg-line" aria-label="Microphone level"><span className="block h-full bg-danger transition-[width]" style={{ width: `${Math.round(mic.level * 100)}%` }} /></span>
              <IconButton label="Cancel recording (Esc)" onClick={cancelMic}><X size={14} /></IconButton>
            </span>
          ) : (
            <IconButton label={vinfo.models.length ? "Speak your message" : "Download a voice model to speak your message"} disabled={busy} onClick={startMic}><Mic size={16} /></IconButton>
          )
        )}
        {busy ? (
          <IconButton label="Stop (Esc)" onClick={onStop} className="bg-ink text-white hover:bg-ink/85 hover:text-white"><Square size={14} fill="currentColor" /></IconButton>
        ) : (
          <IconButton label="Send (Enter)" onClick={() => send()} disabled={(!text.trim() && !files.length) || reading > 0} className="bg-accent text-white hover:bg-accent-hover hover:text-white"><ArrowUp size={16} /></IconButton>
        )}
      </div>
    </div>
  );
}
