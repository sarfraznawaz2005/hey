import { useEffect, useMemo, useRef, useState } from "react";
import { Brain, ChevronDown, ChevronLeft, ChevronRight, Copy, Dices, Download, FastForward, FileText, Image as ImageIcon, Images, Info, Pencil, RefreshCw, Search, Trash2, Volume2, VolumeX, X } from "lucide-react";
import { Markdown, CopyButton } from "./Markdown";
import { Button, IconButton, Modal, Tip } from "./ui";
import { images, savePicture, type ImageJob } from "../lib/api";
import { progressOf, splitImages, type Picture } from "../lib/images";
import { flowOf, splitAttachments, STATS_HELP, thoughtSoFar, statsLine, QUICK_READ, stepTime } from "../lib/chat";
import { splitThought } from "../lib/think";
import { plainText } from "../lib/exporters";
import type { Message } from "../lib/types";
import { cn } from "../lib/cn";
import { canSpeak, readAloud, speakable, stopReading } from "../lib/speech";

function Thinking({ text, seconds, short, live }: { text: string; seconds?: number; short?: boolean; live: boolean }) {
  const [open, setOpen] = useState(false);
  const shown = live || open;
  return (
    <div className="mb-3 rounded-lg border border-line bg-panel">
      <button
        aria-expanded={shown}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-muted hover:text-ink"
      >
        <Brain size={15} />
        <span className={cn(live && "animate-pulse")}>{short ? "Short thought to choose a tool" : live ? "Thinking…" : seconds === undefined ? "Thought" : `Thought for ${seconds.toFixed(1)} s`}</span>
        <ChevronDown size={15} className={cn("ml-auto transition-transform", shown && "rotate-180")} />
      </button>
      {/* No height limit and no scrollbars: the box grows with the text, and long words (URLs) wrap too. */}
      {shown && <div data-testid="thinking-text" className="border-t border-line px-3 py-2 text-sm whitespace-pre-wrap text-muted [overflow-wrap:anywhere]">{text}</div>}
    </div>
  );
}

/** Reads the answer with a Windows voice. It stops on a second click, for a new answer, and when the message goes away. */
function ReadAloud({ text, busy }: { text: string; busy: boolean }) {
  const any = useMemo(() => !!speakable(text), [text]);
  const [on, setOn] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const live = useRef(false);
  live.current = on;
  useEffect(() => { if (busy && live.current) stopReading(); }, [busy]);
  useEffect(() => () => { if (live.current) stopReading(); }, []);
  const start = () => {
    setNote(null);
    setOn(true);
    readAloud(text, (err) => { setOn(false); setNote(err ?? null); });
  };
  if (!any) return null;
  return (
    <>
      <IconButton label={on ? "Stop reading" : "Read aloud"} active={on} disabled={busy} onClick={on ? stopReading : start}>{on ? <VolumeX size={14} /> : <Volume2 size={14} />}</IconButton>
      {note && <span role="status">{note}</span>}
    </>
  );
}

/** The user's bubble: attached files show as small chips, not as their whole text. */
function UserText({ content }: { content: string }) {
  const { files, text } = splitAttachments(content);
  return (
    <>
      {files.length > 0 && (
        <ul aria-label="Attached files" className="mb-1 flex max-w-[85%] flex-wrap justify-end gap-1.5">
          {files.map((f, i) => (
            <li key={i} className="flex items-center gap-1.5 rounded-lg border border-line bg-panel px-2 py-1 text-xs text-muted">
              {f.image ? <ImageIcon size={13} /> : <FileText size={13} />}
              <span className="max-w-60 truncate">{f.name}</span>
            </li>
          ))}
        </ul>
      )}
      {text && <div className="max-w-[85%] rounded-2xl bg-accent-soft px-4 py-2.5 whitespace-pre-wrap [overflow-wrap:anywhere]">{text}</div>}
    </>
  );
}

/** A picture from the pictures folder; click = full size. Save as, Copy, variations and a new seed. */
function PictureCard({ pic, busy, onPicture }: { pic: Picture; busy: boolean; onPicture?: (prompt: string, opts: { n?: number }) => void }) {
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [big, setBig] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    images.url(pic.file).then(setSrc, () => setFailed(true));
  }, [pic.file]);
  const flash = (t: string) => { setNote(t); setTimeout(() => setNote(null), 2000); };
  const copy = async () => {
    try {
      const blob = await images.blob(pic.file); // not fetch(src): the page rules (CSP) block blob: links
      await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
      flash("Copied");
    } catch (e) {
      flash(`Could not copy: ${e}`);
    }
  };
  if (failed) return <p className="mb-2 rounded-lg border border-line p-3 text-sm text-muted">The picture {pic.file} is not in the pictures folder any more.</p>;
  return (
    <figure className="mb-2" data-testid="picture">
      <button onClick={() => setBig(true)} aria-label={`Show full size: ${pic.prompt}`} className="block overflow-hidden rounded-xl border border-line">
        {src ? <img src={src} alt={pic.prompt} className="max-h-96 max-w-full" /> : <div className="size-64 animate-pulse bg-panel" />}
      </button>
      <figcaption className="mt-1 flex flex-wrap items-center gap-1 text-xs text-muted">
        <IconButton label="Save as" disabled={!src} onClick={() => savePicture(pic.file).then((p) => p && flash(`Saved ${p}`), (e) => flash(String(e)))}><Download size={14} /></IconButton>
        <IconButton label="Copy picture" disabled={!src} onClick={copy}><Copy size={14} /></IconButton>
        {onPicture && <IconButton label="Make variations (2 new pictures)" disabled={busy} onClick={() => onPicture(pic.prompt, { n: 2 })}><Images size={14} /></IconButton>}
        {onPicture && <IconButton label="Again with a new seed" disabled={busy} onClick={() => onPicture(pic.prompt, { n: 1 })}><Dices size={14} /></IconButton>}
        <span className="ml-1 truncate" title={pic.prompt}>{note ?? pic.prompt}</span>
      </figcaption>
      <Modal open={big} onOpenChange={setBig} title={pic.prompt} wide>
        {src && <img src={src} alt={pic.prompt} className="w-full rounded-lg" />}
      </Modal>
    </figure>
  );
}

/** The card while a picture is made: stage, steps, a bar and Cancel (PLAN 15.2). */
export function LivePicture({ prompt, job, onCancel }: { prompt: string; job: ImageJob | null; onCancel: () => void }) {
  const { line, share } = progressOf(job);
  return (
    <div role="status" aria-label="Making a picture" className="w-72 rounded-xl border border-line bg-panel p-3 text-sm">
      <p className="truncate font-medium" title={prompt}>{prompt || "Your picture"}</p>
      <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-line">
        <div className={share == null ? "h-full w-1/3 animate-pulse bg-accent" : "h-full bg-accent transition-all"} style={share == null ? undefined : { width: `${Math.max(5, share * 100)}%` }} />
      </div>
      <div className="mt-2 flex items-center justify-between text-xs text-muted">
        <span data-testid="picture-progress">{job ? line : "Getting ready"}</span>
        <Button onClick={onCancel}><X size={13} /> Cancel</Button>
      </div>
    </div>
  );
}

type Props = {
  msg: Message;
  streaming?: boolean;
  isLast: boolean;
  busy: boolean;
  onRegenerate: () => void;
  onSwitch: (i: number) => void;
  onEdit: (text: string) => void;
  onDelete: () => void;
  onContinue: () => void;
  /** Answer again after reading the whole file. */
  onReadAll?: () => void;
  /** Open web pages and answer again, after a quick web answer. */
  onDeeper?: () => void;
  /** Make variations / a new seed for a picture in this message. */
  onPicture?: (prompt: string, opts: { n?: number }) => void;
};

export function MessageItem({ msg, streaming, isLast, busy, onRegenerate, onSwitch, onEdit, onDelete, onContinue, onReadAll, onDeeper, onPicture }: Props) {
  const [editing, setEditing] = useState<string | null>(null);
  const n = msg.versions.length;

  if (msg.role === "user") {
    return (
      <div className="group flex flex-col items-end" data-testid="msg-user">
        {editing !== null ? (
          <div className="w-full rounded-xl border border-line p-3 shadow-soft">
            <textarea
              aria-label="Edit message"
              autoFocus
              value={editing}
              onChange={(e) => setEditing(e.target.value)}
              rows={Math.min(10, editing.split("\n").length + 1)}
              className="w-full resize-none bg-transparent outline-none"
            />
            <div className="mt-2 flex justify-end gap-2">
              <Button onClick={() => setEditing(null)}>Cancel</Button>
              <Button variant="primary" disabled={!editing.trim() || busy} onClick={() => { onEdit(editing); setEditing(null); }}>
                Save and send
              </Button>
            </div>
          </div>
        ) : (
          <UserText content={msg.content} />
        )}
        {editing === null && (
          <div className="mt-1 flex gap-1 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
            <CopyButton icon text={msg.content} />
            <IconButton label="Edit and resend" disabled={busy} onClick={() => setEditing(msg.content)}><Pencil size={14} /></IconButton>
            <IconButton label="Delete message" disabled={busy} onClick={onDelete}><Trash2 size={14} /></IconButton>
          </div>
        )}
      </div>
    );
  }

  const flow = flowOf(msg);
  const before = thoughtSoFar(flow);
  const saved = splitThought(msg.content);
  const lastThought = [msg.reasoning?.slice(before.end), saved.thought].filter(Boolean).join("\n\n");
  /** The flow, with tool steps that follow each other in one list, and each thought with its words. */
  const groups: ({ tools: string[] } | { text: string } | { thought: number; s: number; words: string })[] = [];
  let from = 0;
  for (const d of flow) {
    const last = groups.at(-1);
    if ("thought" in d) { groups.push({ ...d, words: msg.reasoning?.slice(from, d.thought) ?? "" }); from = d.thought; }
    else if ("text" in d) groups.push(d);
    else if (last && "tools" in last) last.tools.push(d.tool);
    else groups.push({ tools: [d.tool] });
  }
  const { pictures: all, text } = splitImages(saved.text);
  /** `content` has every picture (for copy, export and the model); one that shows in the flow shows only there. */
  const pictures = all.filter((p) => !flow.some((d) => "text" in d && d.text.includes(p.file)));
  const stats = statsLine(msg.stats);
  /** Only the error is there; App shows it with Retry. */
  const failed = !!msg.stats?.error && !msg.content;
  const cut = msg.stats?.finish === "length" || msg.stats?.finish === "stopped" || msg.stats?.finish === "error";
  return (
    <div className="group" data-testid="msg-assistant">
      {msg.stats?.note && (
        <p role="note" className="mb-3 flex items-start gap-2 rounded-lg border border-info/25 bg-info-soft px-3 py-2 text-sm"><Info size={15} className="mt-0.5 shrink-0 text-info" /> <span>{msg.stats.note}{isLast && !streaming && onReadAll && msg.stats.note.includes(QUICK_READ) && <> <button disabled={busy} onClick={onReadAll} className="font-medium text-accent underline disabled:opacity-50">Read everything (slow)</button></>}</span></p>
      )}
      {groups.map((g, i) => {
        if ("thought" in g) return <Thinking key={i} text={g.words} seconds={g.s} short={msg.stats?.tool_thought} live={false} />;
        if ("text" in g) {
          const part = splitImages(g.text);
          return (
            <div key={i} className="mb-3">
              {part.pictures.map((p) => <PictureCard key={p.file} pic={p} busy={busy} onPicture={onPicture} />)}
              {part.text && <Markdown text={part.text} />}
            </div>
          );
        }
        return (
          <ul key={i} className="mb-2 space-y-0.5 text-xs text-muted" aria-label="Tool steps">
            {g.tools.map((t, j) => {
              const [step, time] = stepTime(t);
              const [name] = /^[\w-]+/.exec(step) ?? [""]; // each step starts with the name of its tool
              return <li key={j} className="flex gap-2 font-mono"><span className="min-w-0 truncate">· <span className="font-medium text-accent">{name}</span>{step.slice(name.length)}</span>{time && <span className="shrink-0 text-muted">{time}</span>}</li>;
            })}
          </ul>
        );
      })}
      {lastThought && <Thinking text={lastThought} seconds={saved.thought && !msg.stats?.thinking_s ? undefined : (msg.stats?.thinking_s ?? 0) - before.s} short={msg.stats?.tool_thought} live={!!streaming && !text} />}
      {msg.stats?.picture_from && pictures.length > 0 && (
        <p className="mb-1 flex items-center gap-1.5 text-xs text-muted" data-testid="picture-from"><Images size={13} className="shrink-0" /> <span className="truncate">{msg.stats.picture_from}</span></p>
      )}
      {pictures.map((p) => <PictureCard key={p.file} pic={p} busy={busy} onPicture={onPicture} />)}
      {text ? <Markdown text={text} /> : streaming || failed || all.length || flow.some((d) => "text" in d) ? null : <p className="text-sm text-muted italic">(empty answer)</p>}
      {streaming && text && <span className="ml-0.5 inline-block h-4 w-2 animate-pulse rounded-sm bg-ink/60 align-middle" aria-hidden />}
      {isLast && !streaming && onDeeper && msg.stats?.quick && (
        <Tip text="Hey opens web pages and writes a fuller answer. This can take some minutes. The quick answer stays.">
          <Button className="mt-3" disabled={busy} onClick={onDeeper}><Search size={14} /> Look deeper</Button>
        </Tip>
      )}
      {!streaming && (
        <div className="mt-2 flex flex-wrap items-center gap-1 text-xs text-muted">
          {n > 1 && (
            <span className="mr-1 inline-flex items-center">
              <IconButton label="Previous version" disabled={busy || msg.active === 0} onClick={() => onSwitch(msg.active - 1)}><ChevronLeft size={14} /></IconButton>
              <span aria-label="Answer version">{msg.active + 1}/{n}</span>
              <IconButton label="Next version" disabled={busy || msg.active >= n - 1} onClick={() => onSwitch(msg.active + 1)}><ChevronRight size={14} /></IconButton>
            </span>
          )}
          {!failed && <CopyButton icon text={plainText(saved.text)} />}
          {!failed && canSpeak && <ReadAloud text={text} busy={busy} />}
          {isLast && !failed && <IconButton label="Regenerate" disabled={busy} onClick={onRegenerate}><RefreshCw size={14} /></IconButton>}
          {isLast && cut && !failed && <IconButton label="Continue the answer" disabled={busy} onClick={onContinue}><FastForward size={14} /></IconButton>}
          <IconButton label="Delete message" disabled={busy} onClick={onDelete}><Trash2 size={14} /></IconButton>
          {stats && <Tip text={STATS_HELP}><span className="ml-2 tabular-nums" data-testid="stats">{stats}</span></Tip>}
          {msg.stats?.finish === "stopped" && <span className="ml-2">· stopped</span>}
          {msg.stats?.finish === "error" && !failed && <span className="ml-2">· not complete</span>}
          {msg.stats?.finish === "length" && <span className="ml-2">· cut off at the token limit</span>}
        </div>
      )}
    </div>
  );
}
