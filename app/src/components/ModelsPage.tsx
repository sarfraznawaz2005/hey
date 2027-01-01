// Models page (PLAN 7.4-7.6): installed models, downloads, suggested models, Hugging Face search, any URL.
import { useEffect, useRef, useState } from "react";
import { DropdownMenu } from "radix-ui";
import { Check, Download as DownloadIcon, FlaskConical, FolderOpen, Link, Loader2, MessageSquare, MoreHorizontal, Pause, Pencil, Play, Search, SlidersHorizontal, Trash2, TriangleAlert, X } from "lucide-react";
import { Button, Chip, Confirm, fieldCls, gb, IconButton, itemCls, menuCls, Modal, MoeTag, Tag, WorksTag } from "./ui";
import { ModelDetails } from "./ModelDetails";
import { SavedModels } from "./SavedModels";
import { engineStatus, images, models as api, prefs, type ImageModel } from "../lib/api";
import { CATALOG, IMAGE_CATALOG, sources, SUGGESTED, UNCENSORED_NOTE, catalogPath, isUncensored, type CatalogEntry } from "../lib/catalog";
import type { Download, DownloadSource, ModelInfo, Peek } from "../lib/types";
import { cn } from "../lib/cn";
import { slowDense } from "../lib/hf";
import { PARAMS } from "../lib/params";
import { ModelTest, VERDICT_COLOR } from "./ModelTest";
import { counted, passed, savedTest, verdict, type TestMode, type TestResult } from "../lib/modeltest";

/**
 * Does a model of `bytes` fit this PC? Need = file + about 1.5 GB (context memory and llama-server).
 * shortcut: a fixed 1.5 GB, not the engine's exact KV estimate (PLAN 6.5); the load check stays the real gate.
 * Good up to 65% of the RAM (Windows and a browser need the rest), tight up to 90%, else too big.
 */
export function fit(bytes: number, totalRam: number): { level: "good" | "tight" | "big"; text: string } {
  const need = bytes + 1.5e9;
  const r = need / totalRam;
  // GiB, like Windows shows RAM ("32 GB", not "34 GB").
  const n = `about ${Math.round(need / 2 ** 30)} GB of your ${Math.round(totalRam / 2 ** 30)} GB RAM`;
  if (r <= 0.65) return { level: "good", text: `Runs well on this PC. Needs ${n}.` };
  if (r <= 0.9) return { level: "tight", text: `Runs, but close other apps first. Needs ${n}.` };
  return { level: "big", text: `Too big for this PC. Needs ${n}.` };
}

/** Models that run well on this PC first, then small to big. An unknown size goes last. */
export function byFit<T>(items: readonly T[], bytes: (x: T) => number, ram: number | null): T[] {
  const rank = (b: number) => (!b ? 3 : ram ? ["good", "tight", "big"].indexOf(fit(b, ram).level) : 0);
  return [...items].sort((a, b) => rank(bytes(a)) - rank(bytes(b)) || bytes(a) - bytes(b));
}

function Fit({ bytes, ram }: { bytes: number; ram: number | null }) {
  if (!ram || !bytes) return null;
  const f = fit(bytes, ram);
  const color = { good: "bg-emerald-500", tight: "bg-amber-500", big: "bg-red-500" }[f.level];
  return (
    <p className={cn("mt-2 flex items-center gap-1.5 text-xs", f.level === "big" ? "text-danger" : f.level === "tight" ? "text-warn" : "text-muted")}>
      <span aria-hidden className={cn("size-2 shrink-0 rounded-full", color)} /> {f.text}
    </p>
  );
}

/** Too big for this PC in each form: the smallest files have about 2 bits per parameter. */
export const tooBig = (params: number | null | undefined, ram: number | null) => !!params && !!ram && fit(params / 4, ram).level === "big";

/** The engine knows the type name, but this file has a part that is newer. */
export const newerForm = (arch?: string | null) => `This file is a newer form of the model type "${arch}". This engine may not load it.`;

/** The engine cannot load this type of model. */
export const unknownType = (arch?: string | null) => `This engine does not know the model type "${arch}", so the model will not load. A newer engine may know it: Settings > Engine.`;

/** "2026-04" or "2026-04-01T…" -> "Apr 2026" */
export const month = (d: string) => new Date(`${d.slice(0, 7)}-01T00:00:00Z`).toLocaleDateString("en-US", { month: "short", year: "numeric", timeZone: "UTC" });

/** 30532122624 -> "30.5B" */
export const count = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)}B` : `${Math.round(n / 1e6)}M`);
const ctxText = (n: number) => (n >= 1024 ? `${Math.round(n / 1024)}k tokens` : `${n} tokens`);

export function ago(unixSecs: number, now = Date.now()): string {
  const s = Math.max(0, Math.round(now / 1000 - unixSecs));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return `${Math.floor(s / 86400)} days ago`;
}

/**
 * "Good at" tags for a model that is not in the catalog. A GGUF file does not say what a model is good at,
 * so this is a guess from the name and the active parameters (user choice 2026-12-22).
 */
export function guessTags(m: ModelInfo): string[] {
  // Whole words only: "Qwen3-Coder-30B" yes, "decoder" no. Digits count as a break ("starcoder2").
  const coding = /(^|[^a-z])(code|coder|coding|codestral|devstral|starcoder)([^a-z]|$)/i.test(m.id);
  const active = m.params.active ?? m.params.total;
  const tags = [];
  if (coding) tags.push("Coding");
  else if (!m.capabilities.vision) tags.push("General");
  if (m.moe && active && active <= 2e9) tags.push("Fastest");
  return tags;
}

/** Ready searches below the search field: three lists, then famous model families. "" = popular now. */
const SHORTCUTS: [string, string][] = [
  ["Popular now", ""], ["Uncensored", "uncensored"], ["Finetunes", "distill"],
  ["Qwen", "qwen"], ["Gemma", "gemma"], ["LFM", "lfm"], ["Nemotron", "nemotron"], ["Granite", "granite"], ["Ling", "ling"],
  ["DeepSeek", "deepseek"], ["GLM", "glm"], ["Mistral", "mistral"], ["Llama", "llama"], ["gpt-oss", "gpt-oss"],
];

function eta(d: Download): string {
  if (!d.size || d.speed <= 0) return "";
  const left = (d.size - d.done) / d.speed;
  return left < 60 ? `${Math.round(left)} s left` : left < 3600 ? `${Math.round(left / 60)} min left` : `${(left / 3600).toFixed(1)} h left`;
}

type Props = {
  models: ModelInfo[];
  onChanged: () => Promise<unknown>;
  onChat: (id: string) => void;
  /** Runs `then` now, or after the one-time "not MoE" confirm (PLAN 14.2). */
  guard: (id: string, then: () => void) => void;
  /** An engine notice ("loading model …") as text for the user. */
  notice: (text: string) => string;
  toast: (t: string) => void;
};

type Pending = { title: string; sources: DownloadSource[]; peeks: Peek[] | null; error: string | null };

export function ModelsPage({ models, onChanged, onChat, guard, toast, notice }: Props) {
  const [downloads, setDownloads] = useState<Download[]>([]);
  /** Live from Hugging Face: the main file size and the total with the mmproj file. */
  const [sizes, setSizes] = useState<Record<string, { main: number; total: number } | "error">>({});
  const [busyId, setBusyId] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null);
  const [toDelete, setToDelete] = useState<ModelInfo | null>(null);
  const [toNuke, setToNuke] = useState<{ m: ModelInfo; why: string } | null>(null);
  const [toCancel, setToCancel] = useState<Download | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [q, setQ] = useState("");
  const [found, setFound] = useState<{ id: string; downloads: number; known?: boolean | null; params?: number | null; created?: string | null }[] | null>(null);
  const [searching, setSearching] = useState(false);
  /** The found model whose details are open. */
  const [details, setDetails] = useState<string | null>(null);
  /** Found models the user keeps for later: Hugging Face repos, in settings.json. */
  const [saved, setSaved] = useState<string[]>([]);
  const asked = useRef("");
  const [url, setUrl] = useState("");
  const [folder, setFolder] = useState("");
  const done = useRef(new Set<string>());
  const [ram, setRam] = useState<number | null>(null);
  const [tuning, setTuning] = useState<string | null>(null);

  useEffect(() => {
    engineStatus().then((s) => setRam(s.ram?.total_bytes ?? null), () => {});
    prefs.get().then((p) => setSaved((p.saved_models as string[] | undefined) ?? []), () => {});
  }, []);

  const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e));

  // Downloads: poll while the page is open. A finished one refreshes the model list.
  useEffect(() => {
    let stop = false;
    const poll = async () => {
      try {
        const list = await api.downloads();
        if (stop) return;
        setDownloads(list);
        const ids = list.filter((d) => d.state === "done").map((d) => d.id);
        const fresh = ids.some((id) => !done.current.has(id));
        // Only what is done now: a model that was deleted and downloaded again must count as new.
        done.current = new Set(ids);
        if (fresh) await onChanged();
      } catch {
        /* the engine restarts; try again */
      }
    };
    poll();
    const t = setInterval(poll, 1000);
    return () => { stop = true; clearInterval(t); };
  }, [onChanged]);

  // Live sizes of the suggested models from Hugging Face (never stored in the catalog).
  useEffect(() => {
    for (const c of CATALOG) {
      api.hfFiles(c.repo)
        .then((files) => {
          const size = (f?: string) => files.find((x) => x.file === f)?.size ?? 0;
          const main = size(c.file);
          setSizes((s) => ({ ...s, [c.name]: main ? { main, total: main + size(c.mmproj) } : "error" }));
        })
        .catch(() => setSizes((s) => ({ ...s, [c.name]: "error" })));
    }
  }, []);

  const act = async (id: string, f: () => Promise<unknown>, msg?: string) => {
    setBusyId(id);
    try {
      await f();
      if (msg) toast(msg);
    } catch (e) {
      fail(e);
    }
    setBusyId(null);
    await onChanged().catch(() => {});
  };

  const ask = (title: string, sources: DownloadSource[]) => {
    setPending({ title, sources, peeks: null, error: null });
    Promise.all(sources.map((s) => api.peek(s)))
      .then((peeks) => setPending((p) => (p && p.sources === sources ? { ...p, peeks } : p)))
      .catch((e) => setPending((p) => (p && p.sources === sources ? { ...p, error: e instanceof Error ? e.message : String(e) } : p)));
  };

  const start = async (sources: DownloadSource[]) => {
    setPending(null);
    try {
      // The image reader file first: the model shows up when its main file arrives.
      for (const s of [...sources].reverse()) await api.download(s);
      setDownloads(await api.downloads());
    } catch (e) {
      fail(e);
    }
  };

  // `term`: a shortcut button. "" = the models that are popular now.
  const search = async (term?: string) => {
    const want = term ?? q;
    if (term === undefined && !q.trim()) return;
    if (term !== undefined) setQ(term);
    setSearching(true);
    asked.current = want;
    try {
      const r = await api.hfSearch(want);
      if (asked.current === want) setFound(r); // not when the field was emptied meanwhile
    } catch (e) {
      fail(e);
    }
    setSearching(false);
  };

  const keep = (repo: string, on: boolean) =>
    prefs.set(`saved_model.${repo}`, on ? "true" : "none").then(() => {
      setSaved((l) => [...l.filter((r) => r !== repo), ...(on ? [repo] : [])]);
      toast(on ? "Added to Your list on the Models page." : "Removed from your list.");
    }, fail);

  const saveName = (m: ModelInfo, name: string) => {
    setRenaming(null);
    const n = name.trim();
    if (n === m.display_name) return;
    act(m.id, () => api.rename(m.id, n || null));
  };

  const bytesOf = (c: CatalogEntry) => { const s = sizes[c.name]; return typeof s === "object" ? s.total : 0; };
  // Sorted once, when all sizes are there, so the cards do not jump again and again.
  const suggested = SUGGESTED.every((c) => sizes[c.name]) ? byFit(SUGGESTED, bytesOf, ram) : SUGGESTED;

  const installed = (path: string) => models.some((m) => m.file === path);
  // Same path, or a renamed copy with the exact same byte size.
  const named = useRef(new Set<string>());
  const entryFor = (m: ModelInfo) => CATALOG.find((c) => catalogPath(c) === m.file || (!c.mmproj && typeof sizes[c.name] === "object" && (sizes[c.name] as { main: number }).main === m.size_bytes));
  // A finished file in a model folder (for example the mmproj file) belongs to the model in that folder.
  const inModel = (id: string) => installed(id) || (id.includes("/") && models.some((m) => m.file.startsWith(id.split("/")[0] + "/")));
  // A suggested model with no name of its own gets the short catalog name, saved in settings, so the
  // chat picker, the tray menu and the CLI show it too. Once per model and page visit; a cleared name comes back.
  useEffect(() => {
    const todo = models.flatMap((m) => {
      const c = m.display_name === m.id && !named.current.has(m.id) ? entryFor(m) : undefined;
      return c ? [{ id: m.id, name: c.name }] : [];
    });
    if (!todo.length) return;
    todo.forEach((t) => named.current.add(t.id));
    Promise.all(todo.map((t) => api.rename(t.id, t.name))).then(() => onChanged(), () => {});
  });

  const [testing, setTesting] = useState<{ m: ModelInfo; saved: TestResult | null; mode: TestMode } | null>(null);
  // A finished picture model shows in its own section below.
  const shown = downloads.filter((d) => d.state !== "canceled" && !(d.state === "done" && (inModel(d.id) || d.id.startsWith("image-models/"))));

  return (
    <div className="flex-1 overflow-y-auto">
      {testing && <ModelTest {...testing} notice={notice} onSaved={() => { onChanged().catch(() => {}); }} onClose={() => { setTesting(null); onChanged().catch(() => {}); }} />}
      <div className="mx-auto flex max-w-[900px] flex-col gap-8 px-6 py-8">
        {shown.length > 0 && (
          <section aria-label="Downloads">
            <h2 className="mb-3 text-base font-semibold">Downloads</h2>
            <ul className="flex flex-col gap-2">
              {shown.map((d) => {
                const pct = d.size ? Math.min(100, (d.done / d.size) * 100) : 0;
                return (
                  <li key={d.id} className="rounded-xl border border-line p-3">
                    <div className="flex items-center gap-2 text-sm">
                      <span className="truncate font-medium">{d.id}</span>
                      <span className="ml-auto shrink-0 text-xs text-muted tabular-nums">
                        {d.state === "running" && `${pct.toFixed(1)}% · ${gb(d.done)} of ${d.size ? gb(d.size) : "?"} · ${(d.speed / 1e6).toFixed(1)} MB/s ${eta(d)}`}
                        {d.state === "paused" && `Paused at ${pct.toFixed(1)}%`}
                        {d.state === "verifying" && "Checking the file (SHA-256)…"}
                        {d.state === "done" && "Done"}
                        {d.state === "failed" && "Failed"}
                      </span>
                      {d.state === "running" && <IconButton label="Pause" onClick={() => api.control(d.id, "pause").catch(fail)}><Pause size={15} /></IconButton>}
                      {(d.state === "paused" || d.state === "failed") && <IconButton label="Resume" onClick={() => api.control(d.id, "resume").catch(fail)}><Play size={15} /></IconButton>}
                      {d.state !== "done" && d.state !== "verifying" && <IconButton label="Cancel" onClick={() => setToCancel(d)}><X size={15} /></IconButton>}
                    </div>
                    <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-panel" role="progressbar" aria-label={`${d.id} progress`} aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}>
                      <div className={cn("h-full rounded-full transition-[width]", d.state === "failed" ? "bg-danger" : "bg-accent")} style={{ width: `${pct}%` }} />
                    </div>
                    {d.notice && <p className="mt-2 text-xs text-muted">{d.notice}</p>}
                    {d.error && <p className="mt-2 text-xs text-danger">{d.error}</p>}
                    {d.state === "done" && slowDense(d) && <p className="mt-2 text-xs text-warn">This file is not MoE. It will be slow on this PC.</p>}
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        <section aria-label="Installed models">
          <h2 className="mb-3 text-base font-semibold">Installed models</h2>
          {models.length === 0 && <p className="rounded-xl border border-dashed border-line p-6 text-center text-sm text-muted">No models yet. Download a suggested model below.</p>}
          <ul className="flex flex-col gap-3">
            {byFit(models, (m) => m.size_bytes, ram).map((m) => {
              const tested = savedTest(m);
              return (
              <li key={m.id} className="rounded-xl border border-line p-4">
                <div className="flex items-start gap-2">
                  <div className="min-w-0 flex-1">
                    {renaming?.id === m.id ? (
                      <input
                        autoFocus
                        aria-label="Model name"
                        value={renaming.name}
                        onChange={(e) => setRenaming({ id: m.id, name: e.target.value })}
                        onBlur={() => saveName(m, renaming.name)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                          if (e.key === "Escape") { e.preventDefault(); setRenaming(null); }
                        }}
                        className="h-8 w-full max-w-sm rounded-lg border border-accent bg-bg px-2 text-sm font-semibold outline-none"
                      />
                    ) : (
                      <p className="flex items-center gap-1 font-semibold">
                        <span className="truncate">{m.display_name}</span>
                        <IconButton label="Rename" className="size-6" onClick={() => setRenaming({ id: m.id, name: m.display_name })}><Pencil size={13} /></IconButton>
                      </p>
                    )}
                    <p className="truncate text-xs text-muted">{m.file} · {gb(m.size_bytes)}</p>
                  </div>
                  {m.from && <span title={`Hey uses this file where it is. To delete it, use ${m.from === "Other folder" ? "Explorer" : m.from}.`}><Chip>{m.from}</Chip></span>}
                  {m.status === "loaded" && <Chip accent>Loaded</Chip>}
                  {m.status === "loading" && <Chip>Loading…</Chip>}
                </div>
                <div className="mt-2 flex flex-wrap gap-1">
                  {!m.error && <MoeTag moe={m.moe} size={m.size_bytes} tps={m.median_tps} />}
                  {isUncensored(m) && <Tag name="Uncensored" />}
                  {(entryFor(m)?.tags ?? guessTags(m)).filter((t) => !["Thinking", "Tools", "Vision", "Small uploader"].includes(t)).map((t) => <Tag key={t} name={t} />)}
                  {m.capabilities.thinking !== "none" && <Tag name="Thinking">Thinking{m.capabilities.thinking === "effort" ? " (effort levels)" : m.capabilities.thinking === "always" ? " (always on)" : ""}</Tag>}
                  {m.capabilities.tools && <Tag name="Tools" />}
                  {m.capabilities.vision && <Tag name="Vision" />}
                  {m.error && <Chip warn>{m.error}</Chip>}
                </div>
                <Fit bytes={m.size_bytes} ram={ram} />
                {tested && (
                  <button className="mt-1 cursor-pointer text-xs hover:underline" onClick={() => setTesting({ m, saved: tested, mode: "quality" })}>
                    Test: {passed(tested)} of {counted(tested)}{tested.tps ? ` · ${tested.tps.toFixed(1)} tok/s` : ""} · <span className={VERDICT_COLOR[verdict(tested)]}>{verdict(tested)}</span>
                  </button>
                )}
                <dl className="mt-3 grid grid-cols-2 gap-x-6 gap-y-1 text-xs sm:grid-cols-3">
                  <Fact k="Parameters" v={m.params.total ? `${count(m.params.total)} total${m.moe && m.params.active ? `, about ${count(m.params.active)} active` : ""}` : "unknown"} />
                  <Fact k="Architecture" v={m.arch ?? "unknown"} />
                  <Fact k="Quant" v={m.quant ?? "unknown"} />
                  {entryFor(m) && <Fact k="Released" v={month(entryFor(m)!.date)} />}
                  <Fact k="Max context" v={m.max_context ? ctxText(m.max_context) : "unknown"} />
                  <Fact k="Speed" v={m.median_tps ? `${m.median_tps.toFixed(1)} tok/s (median)` : "not measured yet"} />
                  <Fact k="Last used" v={m.last_used ? ago(m.last_used) : "never"} />
                </dl>
                {(() => {
                  const uncensored = isUncensored(m);
                  const testedRefusal = uncensored ? savedTest(m, "refusal") : null;
                  return (<>
                <div className="mt-3 flex flex-wrap items-center gap-2">
                  {m.status === "unloaded" ? (
                    <Button disabled={busyId === m.id || !!m.error} onClick={() => guard(m.id, () => act(m.id, () => api.load(m.id), `${m.display_name} is loaded.`))}>
                      {busyId === m.id && <Loader2 size={14} className="animate-spin" />} Load
                    </Button>
                  ) : (
                    <Button disabled={busyId === m.id} onClick={() => act(m.id, api.unload, "The model is unloaded. Its RAM is free.")}>Unload</Button>
                  )}
                  <Button
                    disabled={!!m.error}
                    onClick={() =>
                      guard(m.id, () => {
                        // Load while the user types. A load error (for example too little RAM) shows again on send, with its buttons.
                        if (m.status === "unloaded") api.load(m.id).catch(() => {});
                        onChat(m.id);
                      })
                    }
                  >
                    <MessageSquare size={14} /> Chat
                  </Button>
                  <Button disabled={!!m.error} onClick={() => guard(m.id, () => setTesting({ m, saved: null, mode: "quality" }))}>
                    <FlaskConical size={14} /> {tested ? "Test again" : "Test"}
                  </Button>
                  {uncensored && (
                    <Button disabled={!!m.error} onClick={() => guard(m.id, () => setTesting({ m, saved: null, mode: "refusal" }))}>
                      <FlaskConical size={14} /> {testedRefusal ? "Retest refusals" : "Test refusals"}
                    </Button>
                  )}
                  <Button variant="ghost" aria-expanded={tuning === m.id} onClick={() => setTuning(tuning === m.id ? null : m.id)}>
                    <SlidersHorizontal size={14} /> Model settings
                  </Button>
                  <DropdownMenu.Root>
                    <DropdownMenu.Trigger asChild>
                      <Button variant="ghost" aria-label={`More for ${m.display_name}`}><MoreHorizontal size={16} /></Button>
                    </DropdownMenu.Trigger>
                    <DropdownMenu.Portal>
                      <DropdownMenu.Content align="start" sideOffset={4} className={cn(menuCls, "w-56")}>
                        <DropdownMenu.Item className={itemCls} onSelect={() => act(m.id, () => api.setDefault(m.id, "cli"), `The CLI (hey) now uses ${m.display_name} by default.`)}>
                          <Check size={14} /> Set as CLI default
                        </DropdownMenu.Item>
                        <DropdownMenu.Item className={itemCls} onSelect={() => act(m.id, () => api.setDefault(m.id, "api"), `The API now uses ${m.display_name} by default.`)}>
                          <Check size={14} /> Set as API default
                        </DropdownMenu.Item>
                        {!m.from && <>
                          <DropdownMenu.Item className={itemCls} onSelect={() => api.showInFolder(m.file).catch(fail)}>
                            <FolderOpen size={14} /> Show in folder
                          </DropdownMenu.Item>
                          <DropdownMenu.Item className={cn(itemCls, "text-danger")} onSelect={() => setToDelete(m)}>
                            <Trash2 size={14} /> Delete
                          </DropdownMenu.Item>
                        </>}
                      </DropdownMenu.Content>
                    </DropdownMenu.Portal>
                  </DropdownMenu.Root>
                </div>
                {testedRefusal && (
                  <button className="mt-1 block cursor-pointer text-xs hover:underline" onClick={() => setTesting({ m, saved: testedRefusal, mode: "refusal" })}>
                    Refusal test: {passed(testedRefusal)} of {counted(testedRefusal)} answered · <span className={VERDICT_COLOR[verdict(testedRefusal, "refusal")]}>{verdict(testedRefusal, "refusal")}</span>
                  </button>
                )}
                {tuning === m.id && <ModelSettingsPanel m={m} entry={entryFor(m)} ram={ram} onSaved={onChanged} toast={toast} fail={fail} />}
                  </>); })()}
              </li>
              );
            })}
          </ul>
        </section>

        <ImageModels downloads={downloads} onDownload={ask} />

        <SavedModels repos={saved} models={models} onOpen={setDetails} onRemove={(r) => keep(r, false)} />

        <section aria-label="Suggested models">
          <h2 className="text-base font-semibold">Suggested models</h2>
          <p className="mb-3 text-sm text-muted">MoE models are fast without a graphics card. Models that fit this PC come first, then small to big.</p>
          <ul className="grid gap-3 sm:grid-cols-2">
            {suggested.map((c) => {
              const size = sizes[c.name];
              // Same path, or a renamed copy with the exact same byte size (a re-download would cost GBs).
              const have = installed(catalogPath(c)) || (typeof size === "object" && !c.mmproj && models.some((m) => m.size_bytes === size.main));
              return (
                <li key={c.name} className="flex flex-col rounded-xl border border-line p-4">
                  <p className="font-semibold">{c.name}</p>
                  <p className="truncate text-xs text-muted">{month(c.date)} · {c.official}</p>
                  <div className="mt-1 flex flex-wrap gap-1">
                    <MoeTag moe={!c.dense} size={typeof size === "object" ? size.total : 0} />
                    {c.uncensored && <Tag name="Uncensored" />}
                    {c.tags.map((t) => <Tag key={t} name={t} />)}
                    <Chip>{size === undefined ? "size…" : size === "error" ? "size unknown" : gb(size.total)}</Chip>
                  </div>
                  {typeof size === "object" && <Fit bytes={size.total} ram={ram} />}
                  <p className="mt-2 flex-1 text-sm text-muted">{c.notes}</p>
                  {c.uncensored && <p className="mt-2 flex items-start gap-1.5 text-xs text-warn"><TriangleAlert size={13} className="mt-0.5 shrink-0" /> {UNCENSORED_NOTE}</p>}
                  <div className="mt-3">
                    {have ? (
                      <span className="inline-flex items-center gap-1 text-sm text-muted"><Check size={14} /> Installed</span>
                    ) : (
                      <Button variant="primary" onClick={() => ask(c.name, sources(c))}><DownloadIcon size={14} /> Download</Button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>

        <section aria-label="Find more models">
          <h2 className="mb-3 text-base font-semibold">Find more on Hugging Face</h2>
          <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); search(); }}>
            <div className="relative flex-1">
              <Search size={14} className="absolute top-1/2 left-2.5 -translate-y-1/2 text-muted" />
              <input
                type="search"
                aria-label="Search Hugging Face"
                placeholder="For example: qwen3 30b a3b"
                value={q}
                onChange={(e) => { setQ(e.target.value); if (!e.target.value.trim()) { asked.current = ""; setFound(null); } }}
                className="h-8 w-full rounded-lg border border-line bg-bg pr-2 pl-8 text-sm outline-none focus:border-accent"
              />
            </div>
            <Button type="submit" disabled={searching || !q.trim()}>{searching && <Loader2 size={14} className="animate-spin" />} Search</Button>
          </form>
          <div className="mt-2 flex flex-wrap items-center gap-1.5" role="group" aria-label="Ready searches">
            {SHORTCUTS.map(([label, term]) => (
              <Button key={label} className="h-7 px-2 text-xs" disabled={searching} onClick={() => search(term)}>{label}</Button>
            ))}
          </div>
          <p className="mt-1 text-xs text-muted">Pick MoE models (names often have "A3B" or "MoE"). Hey checks each file before the download.</p>
          {found && found.length === 0 && <p className="mt-3 text-sm text-muted">No GGUF repos found.</p>}
          {found && found.length > 0 && (
            <ul className="mt-3 flex flex-col divide-y divide-line rounded-xl border border-line">
              {found.map((r) => (
                <li key={r.id}>
                  <button className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-panel" aria-haspopup="dialog" onClick={() => setDetails(r.id)}>
                    <span className="truncate font-medium">{r.id}</span>
                    <span className="flex shrink-0"><WorksTag known={r.known} tooBig={tooBig(r.params, ram)} /></span>
                    {saved.includes(r.id) && <span className="flex shrink-0"><Chip>In your list</Chip></span>}
                    <span className="ml-auto shrink-0 text-xs text-muted">{r.created && `${month(r.created)} · `}{r.downloads.toLocaleString()} downloads</span>
                  </button>
                </li>
              ))}
            </ul>
          )}

          <h3 className="mt-6 mb-2 text-sm font-semibold">Download from a URL</h3>
          <form className="flex flex-wrap gap-2" onSubmit={(e) => { e.preventDefault(); if (url.trim()) ask("File from a URL", [{ url: url.trim(), folder: folder.trim() || undefined }]); }}>
            <div className="relative min-w-64 flex-1">
              <Link size={14} className="absolute top-1/2 left-2.5 -translate-y-1/2 text-muted" />
              <input
                type="url"
                aria-label="File URL"
                placeholder="https://…/model.gguf"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                className="h-8 w-full rounded-lg border border-line bg-bg pr-2 pl-8 text-sm outline-none focus:border-accent"
              />
            </div>
            <input
              aria-label="Folder (optional, for a model with an mmproj file)"
              placeholder="Folder (optional)"
              value={folder}
              onChange={(e) => setFolder(e.target.value)}
              className={cn(fieldCls, "w-44")}
            />
            <Button type="submit" disabled={!url.trim()}><DownloadIcon size={14} /> Download</Button>
          </form>
        </section>
      </div>

      {details && <ModelDetails repo={details} ram={ram} saved={saved.includes(details)} onSave={(on) => keep(details, on)} onClose={() => setDetails(null)} onDownload={(title, sources) => { setDetails(null); ask(title, sources); }} />}

      <Modal open={!!pending} onOpenChange={(o) => !o && setPending(null)} title={`Download ${pending?.title ?? ""}?`} wide>
        {pending && !pending.peeks && !pending.error && <p className="flex items-center gap-2 text-sm text-muted"><Loader2 size={14} className="animate-spin" /> Checking the file…</p>}
        {pending?.error && <p className="text-sm text-danger">{pending.error}</p>}
        {pending?.peeks?.map((p) => (
          <div key={p.id} className="mb-3 rounded-lg bg-panel p-3 text-sm">
            <p className="font-medium break-all">{p.id}</p>
            <p className="mt-1 text-muted">Size: {p.size ? gb(p.size) : "unknown"}</p>
            <p className="text-muted break-all">From: {p.url}</p>
            {p.installed && <p className="mt-1 text-warn">This file is already in the models folder.</p>}
            {p.known === false && <p className="mt-1 flex items-start gap-1.5 text-warn"><TriangleAlert size={14} className="mt-0.5 shrink-0" /> {unknownType(p.arch)}</p>}
            {p.unsure && <p className="mt-1 flex items-start gap-1.5 text-warn"><TriangleAlert size={14} className="mt-0.5 shrink-0" /> {newerForm(p.arch)}</p>}
            {p.moe === true && <p className="mt-1 text-muted">Type: MoE, so it runs fast on this PC.</p>}
            {p.moe === false && !slowDense(p) && <p className="mt-1 text-muted">Type: not MoE, but small enough to run fast.</p>}
            {slowDense(p) && <p className="mt-1 flex items-start gap-1.5 text-warn"><TriangleAlert size={14} className="mt-0.5 shrink-0" /> This model is not MoE. Expect about 1 tok/s for a 30B model.</p>}
            {p.moe === null && !p.id.toLowerCase().startsWith("mmproj") && !p.id.toLowerCase().includes("/mmproj") && <p className="mt-1 text-muted">Hey could not read the model type before the download. It checks again after.</p>}
          </div>
        ))}
        {pending?.peeks && <Fit bytes={pending.peeks.reduce((n, p) => n + (p.size ?? 0), 0)} ram={ram} />}
        <div className="mt-4 flex justify-end gap-2">
          <Button onClick={() => setPending(null)}>Cancel</Button>
          <Button variant="primary" autoFocus disabled={!pending?.peeks || pending.peeks.some((p) => p.installed)} onClick={() => start(pending!.sources)}>
            <DownloadIcon size={14} /> Download
          </Button>
        </div>
      </Modal>

      <Confirm
        open={!!toDelete}
        onOpenChange={(o) => !o && setToDelete(null)}
        title={`Delete ${toDelete?.display_name}?`}
        text={`Hey unloads it and moves ${toDelete?.file} to the Recycle Bin. Your chats stay.`}
        action="Delete"
        onConfirm={() => {
          const m = toDelete!;
          act(m.id, () =>
            api.remove(m.id).then(
              () => toast(`${m.display_name} is in the Recycle Bin.`),
              (e) => (e?.code === "too_big_for_recycle_bin" ? setToNuke({ m, why: e.message }) : Promise.reject(e)),
            ),
          );
        }}
      />

      <Confirm
        open={!!toNuke}
        onOpenChange={(o) => !o && setToNuke(null)}
        title={`Delete ${toNuke?.m.display_name} for good?`}
        text={`${toNuke?.why} You cannot undo this.`}
        action="Delete for good"
        onConfirm={() => { const m = toNuke!.m; act(m.id, () => api.remove(m.id, true), `${m.display_name} is deleted.`); }}
      />

      <Modal open={!!toCancel} onOpenChange={(o) => !o && setToCancel(null)} title="Cancel this download?">
        <p className="text-sm text-muted">Keep the downloaded part to continue later, or delete it to free the disk space.</p>
        <div className="mt-6 flex justify-end gap-2">
          {/* Keep = pause: the part stays in the list, ready to resume. */}
          <Button onClick={() => { if (toCancel!.state === "running") api.control(toCancel!.id, "pause").catch(fail); setToCancel(null); }}>Keep the part</Button>
          <Button variant="danger" onClick={() => { api.control(toCancel!.id, "cancel", false).catch(fail); setToCancel(null); }}>Delete it</Button>
        </div>
      </Modal>
    </div>
  );
}

const SAMPLERS = ["temperature", "top_p", "top_k", "min_p", "repeat_penalty"] as const;
const label = (k: string) => PARAMS.find((p) => p.key === k)!.label;

/** RAM for a model with `ctx` tokens: the same formula as the engine's RAM check (file + KV cache + 0.5 GB). */
export const ramFor = (m: ModelInfo, ctx: number) => m.size_bytes + (m.kv_bytes_per_token ?? 0) * ctx + 512 * 2 ** 20;

/** Per-model settings (PLAN 7.3): context with a live RAM estimate, and sampler values. Global < model < chat. */
function ModelSettingsPanel({ m, entry, ram, onSaved, toast, fail }: { m: ModelInfo; entry?: CatalogEntry; ram: number | null; onSaved: () => void; toast: (t: string) => void; fail: (e: unknown) => void }) {
  const max = m.max_context ?? 131072;
  const [ctx, setCtx] = useState(m.own_ctx ?? m.context_length);
  const rec = Object.fromEntries(SAMPLERS.filter((k) => entry?.params?.[k] !== undefined).map((k) => [k, entry!.params![k]!])) as Record<string, number>;
  const [vals, setVals] = useState<Record<string, string>>(Object.fromEntries(SAMPLERS.map((k) => [k, m.own_params?.[k]?.toString() ?? ""])));
  const need = ramFor(m, ctx);
  const saveCtx = async () => {
    try {
      const r = await api.setCtx(m.id, ctx);
      toast(r.reloaded && m.status === "loaded" ? `${m.display_name} reloads with ${ctxText(ctx)}.` : `Context saved: ${ctxText(ctx)}.`);
      onSaved();
    } catch (e) {
      fail(e);
    }
  };
  const saveParams = async (v: Record<string, string>) => {
    setVals(v);
    const out: Record<string, number> = {};
    for (const k of SAMPLERS) if (v[k].trim() !== "") out[k] = Number(v[k]);
    try {
      await api.setParams(m.id, out);
      onSaved();
    } catch (e) {
      fail(e);
    }
  };
  return (
    <div className="mt-3 rounded-lg border border-line p-3" aria-label={`Settings for ${m.display_name}`} role="group">
      <label className="flex items-center gap-3 text-xs">
        <span className="w-16 shrink-0 text-muted">Context</span>
        <input type="range" aria-label="Context" min={512} max={max} step={512} value={Math.min(ctx, max)} onChange={(e) => setCtx(Number(e.target.value))} className="flex-1" />
        <span className="w-20 text-right tabular-nums">{ctxText(ctx)}</span>
      </label>
      <p className={cn("mt-1 text-xs", ram && need > ram * 0.9 ? "text-danger" : "text-muted")} data-testid="ram-estimate">
        About {gb(need)} RAM with this context{ram ? ` (this PC: ${gb(ram)})` : ""}. More context remembers more of the chat, but uses more RAM.
      </p>
      <div className="mt-2 flex gap-2">
        <Button disabled={ctx === (m.own_ctx ?? m.context_length)} onClick={saveCtx}>Save context</Button>
        {m.own_ctx && <Button variant="ghost" onClick={async () => { await api.setCtx(m.id, null).catch(fail); onSaved(); }}>Use the default</Button>}
        {m.status === "loaded" && ctx !== m.context_length && <span className="self-center text-xs text-warn">Saving reloads the model.</span>}
      </div>
      <div className="mt-3 grid grid-cols-2 gap-2 sm:grid-cols-5">
        {SAMPLERS.map((k) => (
          <label key={k} className="text-xs text-muted">
            {label(k)}
            <input aria-label={`${label(k)} for ${m.display_name}`} value={vals[k]} placeholder={rec[k]?.toString() ?? "default"}
              onChange={(e) => setVals({ ...vals, [k]: e.target.value })} onBlur={() => saveParams(vals)}
              className={cn(fieldCls, "mt-0.5 w-full text-ink")} />
          </label>
        ))}
      </div>
      <div className="mt-2 flex gap-2">
        {Object.keys(rec).length > 0 && (
          <Button onClick={() => saveParams(Object.fromEntries(SAMPLERS.map((k) => [k, rec[k]?.toString() ?? ""])))}>Reset to recommended</Button>
        )}
        <Button variant="ghost" onClick={() => saveParams(Object.fromEntries(SAMPLERS.map((k) => [k, ""])))}>Clear</Button>
      </div>
      <p className="mt-1 text-xs text-muted">Empty = the value in Settings &gt; Models, else the model's own. A chat's own values come first.</p>
    </div>
  );
}

function Fact({ k, v }: { k: string; v: string }) {
  return (
    <div className="flex gap-1.5">
      <dt className="text-muted">{k}:</dt>
      <dd className="truncate">{v}</dd>
    </div>
  );
}

/** Picture models (PLAN 15.2): their own folder, list and default; not MoE, so no MoE badges. */
function ImageModels({ downloads, onDownload }: { downloads: Download[]; onDownload: (title: string, sources: DownloadSource[]) => void }) {
  const [list, setList] = useState<ImageModel[] | null>(null);
  const [helper, setHelper] = useState<boolean | null>(null);
  const finished = downloads.filter((d) => d.state === "done" && d.id.startsWith("image-models/")).length;
  const load = () => images.models().then(setList, () => setList([]));
  useEffect(() => { load(); prefs.get().then((p) => setHelper(!!p.paths.taesd)).catch(() => {}); }, [finished]); // eslint-disable-line react-hooks/exhaustive-deps
  const setDefault = (id: string) => prefs.set("image_model", id).then(load);
  return (
    <section aria-label="Image models">
      <h2 className="text-base font-semibold">Image models</h2>
      <p className="mb-3 text-sm text-muted">Make pictures from text in chats, with <code>hey image</code> and the API. They are not MoE models; stable-diffusion.cpp runs them.</p>
      {list?.length ? (
        <ul className="mb-3 divide-y divide-line rounded-xl border border-line">
          {list.map((m) => (
            <li key={m.id} className="flex items-center gap-2 px-4 py-3">
              <span className="min-w-0 flex-1 truncate text-sm font-medium">{m.id}</span>
              <Chip>Image</Chip>
              <Chip>{gb(m.size_bytes)}</Chip>
              {m.status.value === "loaded" && <Chip accent>Loaded</Chip>}
              {m.default ? <span className="inline-flex items-center gap-1 text-xs text-muted"><Check size={13} /> Default</span> : <Button onClick={() => setDefault(m.id)}>Use as default</Button>}
            </li>
          ))}
        </ul>
      ) : (
        list && <p className="mb-3 text-sm text-muted">No image model yet.</p>
      )}
      <div className="mb-3 flex gap-2">
        <Button onClick={() => prefs.openDir("image_models")}><FolderOpen size={14} /> Open image models folder</Button>
      </div>
      <ul className="grid gap-3 sm:grid-cols-2">
        {IMAGE_CATALOG.map((c) => {
          const have = !!list?.some((m) => m.id === c.file);
          const src: DownloadSource[] = [
            { repo: c.repo, file: c.file, kind: "image" },
            ...(c.extra && helper === false ? [{ repo: c.extra.repo, file: c.extra.file, folder: c.extra.folder, kind: "image" as const }] : []),
          ];
          return (
            <li key={c.name} className="flex flex-col rounded-xl border border-line p-4">
              <p className="font-semibold">{c.name}</p>
              <p className="truncate text-xs text-muted">{c.official}</p>
              <p className="mt-2 flex-1 text-sm text-muted">{c.notes}</p>
              {c.extra && <p className="mt-1 text-xs text-muted">With {c.extra.why}.</p>}
              <p className="mt-1 text-xs text-muted">{c.license}</p>
              <div className="mt-3">
                {have && helper !== false ? (
                  <span className="inline-flex items-center gap-1 text-sm text-muted"><Check size={14} /> Installed</span>
                ) : (
                  <Button variant="primary" onClick={() => onDownload(c.name, have ? src.slice(1) : src)}><DownloadIcon size={14} /> {have ? "Get the fast finisher" : "Download"}</Button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

