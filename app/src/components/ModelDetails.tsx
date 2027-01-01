import { useEffect, useState } from "react";
import { BookmarkMinus, BookmarkPlus, Check, Download as DownloadIcon, ExternalLink, Loader2, TriangleAlert } from "lucide-react";
import { models as api, win } from "../lib/api";
import { bestFile, groupFiles, quantHint, repoTags, saneTotal } from "../lib/hf";
import { SUGGESTED } from "../lib/catalog";
import type { DownloadSource, HfFile, HfInfo, Peek } from "../lib/types";
import { count, fit, newerForm, tooBig, unknownType } from "./ModelsPage";
import { Button, gb, Modal, sizeRange, Tag, WorksTag } from "./ui";

/** What Hugging Face knows about a found model, and its files. Only facts that are there show; all of it is plain text. */
export function ModelDetails({ repo, ram, saved, onSave, onClose, onDownload }: { repo: string; ram: number | null; /** In the user's own list. */ saved: boolean; onSave: (on: boolean) => void; onClose: () => void; onDownload: (title: string, sources: DownloadSource[]) => void }) {
  const [got, setGot] = useState<{ files: HfFile[]; info: HfInfo } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    api.hfRepo(repo).then((r) => live && setGot(r), (e) => live && setErr(e instanceof Error ? e.message : String(e)));
    return () => { live = false; };
  }, [repo]);
  const i = got?.info;
  // MoE or not, and if the engine knows the type: the start of a model file tells it (2 MB, nothing is saved).
  // The middle one by size: the smallest and the biggest are sometimes helper files (draft model, imatrix, n-gram table).
  const [head, setHead] = useState<Pick<Peek, "moe" | "known" | "arch" | "unsure"> | null>(null);
  const moe = got?.info.moe || head?.moe;
  useEffect(() => {
    if (!got) return;
    const own = groupFiles(got.files).filter((g) => !g.reader);
    const first = own[own.length >> 1]?.files[0];
    if (!first) return setHead({ moe: null });
    let live = true;
    api.peek({ repo, file: first }).then((p) => live && setHead(p), () => live && setHead({ moe: null }));
    return () => { live = false; };
  }, [got, repo]);
  const groups = groupFiles(got?.files ?? []);
  const total = saneTotal(i?.params ?? null, groups);
  const best = ram ? bestFile(groups, (size) => fit(size, ram).level === "good") : null;
  const sizes = groups.filter((g) => !g.reader).map((g) => g.size); // small to big, a split model counts all its parts
  const facts: [string, string | null | undefined][] = i ? [
    ["Made by", repo.split("/")[0]],
    ["Based on", i.base_model],
    ["Parameters", total ? count(total) : null],
    ["Download size", !sizes.length ? null : sizes.length === 1 ? gb(sizes[0]) : `${sizeRange(groups)}. You choose one of ${sizes.length} below.`],
    ["Type", moe === undefined ? "Checking…" : moe ? "MoE: fast without a graphics card" : moe === false ? "Not MoE: files over 3 GB are slow without a graphics card" : "Not known. Hey checks it after the download."],
    ["Architecture", i.arch],
    ["Works with Hey", !head ? "Checking…" : head.known ? "Yes, the engine can load this type" : head.known === false || head.unsure ? null : "Not known. Hey checks it after the download."],
    ["Longest context", i.context ? `${i.context.toLocaleString("en-US")} tokens` : null],
    ["License", i.license],
    ["Published", i.created?.slice(0, 10)],
    ["Last change", i.updated?.slice(0, 10)],
    ["Downloads", i.downloads.toLocaleString("en-US")],
    ["Likes", i.likes.toLocaleString("en-US")],
  ] : [];
  const tags = i ? repoTags(repo, { ...i, moe: !!moe }, groups) : [];
  return (
    <Modal open onOpenChange={(o) => !o && onClose()} title={repo} wide>
      <div className="mb-3">
        {saved ? <Button onClick={() => onSave(false)}><BookmarkMinus size={14} /> Remove from my list</Button>
          : SUGGESTED.some((c) => c.repo === repo) ? <span className="inline-flex items-center gap-1 text-sm text-muted"><Check size={14} /> In the suggested models</span>
          : <Button onClick={() => onSave(true)}><BookmarkPlus size={14} /> Add to my list</Button>}
      </div>
      {!got && !err && <p role="status" className="flex items-center gap-2 text-sm text-muted"><Loader2 size={14} className="animate-spin" /> Reading the details…</p>}
      {err && <p role="alert" className="text-sm text-danger">{err}</p>}
      {i && (
        <>
          {(tags.length > 0 || head) && <div className="mb-3 flex flex-wrap gap-1"><WorksTag known={head?.known} unsure={head?.unsure} tooBig={tooBig(total, ram)} />{tags.map((t) => <Tag key={t} name={t} />)}</div>}
          <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
            {facts.map(([k, v]) => v && <div key={k} className="contents"><dt className="text-muted">{k}</dt><dd className="[overflow-wrap:anywhere]">{v}</dd></div>)}
          </dl>
          {(head?.known === false || head?.unsure) && <p role="alert" className="mt-3 flex items-start gap-1.5 text-sm text-warn"><TriangleAlert size={14} className="mt-0.5 shrink-0" /> {head.unsure ? newerForm(head.arch) : unknownType(head.arch)}</p>}
          {i.gated && <p className="mt-3 flex items-start gap-1.5 text-xs text-warn"><TriangleAlert size={13} className="mt-0.5 shrink-0" /> You must accept the terms of this model on Hugging Face first, and add your token in Settings &gt; Downloads.</p>}
          <h3 className="mt-4 mb-1 text-sm font-semibold">Files</h3>
          <p className="mb-2 text-xs text-muted">All are the same model. A bigger file gives better answers, but it is slower and needs more RAM. A file marked Good balance (Q4) is a good choice.</p>
          {groups.length === 0 && <p className="text-sm text-muted">This repo has no .gguf files.</p>}
          <ul className="divide-y divide-line rounded-lg border border-line">
            {groups.map((g) => {
              const f = ram && !g.reader ? fit(g.size, ram) : null;
              return (
                <li key={g.files[0]} className="flex items-center gap-2 px-3 py-1.5 text-sm">
                  <span className="min-w-0 flex-1">
                    <span className="block truncate" title={g.files[0]}>{g.name}{!g.reader && quantHint(g.name) && <span className="ml-2 text-xs text-muted">{quantHint(g.name)}</span>}{g === best && <span className="ml-2 rounded bg-accent-soft px-1.5 py-0.5 text-[11px] leading-none text-accent">Best for this PC</span>}</span>
                    <span className={f?.level === "big" ? "text-xs text-danger" : f?.level === "tight" ? "text-xs text-warn" : "text-xs text-muted"}>
                      {gb(g.size)}{g.files.length > 1 && ` in ${g.files.length} parts`}{g.reader ? " · extra file for pictures" : f ? ` · ${{ good: "Runs well on this PC", tight: "Runs, but close other apps first", big: "Too big for this PC" }[f.level]}` : ""}
                    </span>
                  </span>
                  <Button aria-label={`Download ${g.name}`} className="h-7" onClick={() => onDownload(g.name, g.files.map((file) => ({ repo, file, ...(g.files.length > 1 && { folder: g.name }) })))}><DownloadIcon size={13} /> Download</Button>
                </li>
              );
            })}
          </ul>
        </>
      )}
      <div className="mt-4 flex justify-between gap-2">
        <Button variant="ghost" onClick={() => win.openLink(`https://huggingface.co/${repo}`).catch(() => {})}><ExternalLink size={14} /> Open on Hugging Face</Button>
        <Button onClick={onClose}>Close</Button>
      </div>
    </Modal>
  );
}
