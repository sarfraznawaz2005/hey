import { useEffect, useState } from "react";
import { Loader2 } from "lucide-react";
import { chatStream, connect, models as modelApi, prefs, voice, type SystemState } from "../lib/api";
import { VOICE_MODELS, VOICE_REPO } from "../lib/voice";
import { type CatalogEntry, sources, SUGGESTED } from "../lib/catalog";
import { statsFrom, statsLine } from "../lib/chat";
import type { ModelInfo } from "../lib/types";
import { fit } from "./ModelsPage";
import { Button, fieldCls, gb, Switch } from "./ui";

type Pc = { cpu: string; threads: number; ram_total: number; ram_free: number; disk_free: number | null; models_dir: string };
const STEPS = ["Welcome", "Models folder", "A model", "Options", "Test"] as const;

type Offer = Pick<CatalogEntry, "name" | "repo" | "file" | "mmproj" | "folder"> & { size: number };

const SMALL = "Ling Tiny 8B";
/** Always offered, last: some people want a model that reads pictures (user choice 2026-12-26). Weaker than Ling Tiny in our test. */
const EYES = "Liquid Vision 2B";

/** What a new user is offered: the biggest model that runs well here, and Ling Tiny if it can run at all (user choice: 8 of 8 in the
 *  model test, Granite Tiny 7 of 8, for nearly the same RAM).
 *  Other smaller models were often wrong in our tests (PLAN 36). */
export function pickOffers(all: Offer[], ram: number, disk: number | null): (Offer & { why: string })[] {
  const can = all.filter((o) => fit(o.size, ram).level !== "big" && (disk === null || o.size < disk));
  const good = can.filter((o) => o.name !== EYES && fit(o.size, ram).level === "good").sort((a, b) => a.size - b.size);
  const best = good.at(-1);
  const base = can.find((o) => o.name === SMALL && o !== best);
  const eyes = can.find((o) => o.name === EYES);
  return [
    ...(best ? [{ ...best, why: "Best for this PC: the strongest model that runs well here." }] : []),
    ...(base ? [{ ...base, why: good.includes(base) ? "Smaller and fast. Good for everyday questions." : "Runs on this PC, but close other apps first." }] : []),
    ...(eyes ? [{ ...eyes, why: "The smallest. Reads pictures you attach." }] : []),
  ];
}

/** First run (PLAN 8.5): this PC, the models folder, a model, the switches, a test message. */
export function Onboarding({ models, refreshModels, onDone }: { models: ModelInfo[]; refreshModels: () => Promise<unknown>; onDone: () => void }) {
  const [step, setStep] = useState(0);
  // The smallest model: it loads fastest and fits the RAM best, so the test answer comes quickly.
  const pick = [...models].sort((a, b) => a.size_bytes - b.size_bytes)[0];
  const [pc, setPc] = useState<Pc | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [sys, setSys] = useState<SystemState | null>(null);
  const [offers, setOffers] = useState<ReturnType<typeof pickOffers> | null>(null);
  const [online, setOnline] = useState(true);
  const [asked, setAsked] = useState<string | null>(null);
  const [place, setPlace] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [answer, setAnswer] = useState<{ text: string; stats: string } | null>(null);
  // Voice model offer (PLAN 16): null = not checked yet, "have" = installed, else its live size.
  const [vm, setVm] = useState<{ size: number | null; state: "have" | "offer" | "started" } | null>(null);
  useEffect(() => {
    if (step !== 3 || vm) return;
    const m = VOICE_MODELS[0];
    voice.info().then((i) => {
      if (i.models.length) return setVm({ size: null, state: "have" });
      modelApi.peek({ repo: VOICE_REPO, file: m.file, kind: "voice" }).then((r) => setVm({ size: r.size, state: "offer" }), () => setVm({ size: null, state: "offer" }));
    }, () => {});
  }, [step, vm]);
  useEffect(() => {
    prefs.pcInfo().then(setPc, (e) => setErr(String(e)));
    prefs.get().then((p) => { setSys(p.system); setPlace(String(p.location ?? "")); }, () => {});
  }, []);
  // Step "A model" with no model: suggestions for this PC, with their live size.
  useEffect(() => {
    if (step !== 2 || models.length || offers || !pc) return;
    (async () => {
      const all = await Promise.all(SUGGESTED.filter((x) => x.tags.includes("Tested")).map(async (c) => {
        const files = await modelApi.hfFiles(c.repo).catch(() => []);
        const size = (f?: string) => files.find((x) => x.file === f)?.size ?? 0;
        return { ...c, size: size(c.file) && size(c.file) + size(c.mmproj) };
      }));
      setOnline(all.every((o) => o.size));
      setOffers(all.every((o) => o.size) ? pickOffers(all, pc.ram_total, pc.disk_free) : []);
    })();
  }, [step, models.length, offers, pc]);

  const run = async (what: string, f: () => Promise<void>) => {
    setBusy(what);
    setErr(null);
    try {
      await f();
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
    setBusy(null);
  };
  const pickFolder = () =>
    run("folder", async () => {
      const f = await prefs.pickFolder();
      if (!f) return;
      await prefs.set("models_dir", f);
      // The engine reads the models folder at start.
      await prefs.restartEngine();
      await connect();
      await refreshModels();
      setPc((x) => x && { ...x, models_dir: f });
    });
  const toggle = (what: "path" | "login", on: boolean) => run(what, async () => setSys(await prefs.system(what, on)));
  const test = () =>
    run("test", async () => {
      const m = pick;
      const t0 = performance.now();
      let text = "";
      let timings: Record<string, number> | null = null;
      for await (const ev of chatStream({ model: m.id, messages: [{ role: "user", content: "Say hello in one short sentence." }], max_tokens: 60 }, new AbortController().signal)) {
        if (ev.type === "content") setAnswer({ text: (text += ev.text), stats: "" });
        if (ev.type === "timings") timings = ev.timings;
      }
      setAnswer({ text, stats: statsLine(statsFrom(timings, null, null, "stop")) || `${((performance.now() - t0) / 1000).toFixed(1)} s` });
    });
  const finish = () => run("finish", async () => { await prefs.set("location", place.trim() || "none"); await prefs.set("onboarded", "true"); onDone(); });

  return (
    <div role="dialog" aria-modal="true" aria-label="Set up Hey" className="fixed inset-0 z-50 flex items-center justify-center bg-ink/30 p-4">
      <div className="flex max-h-full w-full max-w-lg flex-col rounded-2xl bg-bg p-6 shadow-soft">
        <p className="text-xs text-muted">Step {step + 1} of {STEPS.length}: {STEPS[step]}</p>
        <div className="mt-2 min-h-48 overflow-y-auto text-sm">
          {step === 0 && (
            <>
              <h2 className="text-lg font-semibold">Welcome to Hey</h2>
              <p className="mt-2 text-muted">Hey runs AI models on this PC. Nothing leaves it.</p>
              {pc ? (
                <ul className="mt-4 space-y-1">
                  <li>Processor: {pc.cpu || "unknown"} ({pc.threads} threads)</li>
                  <li>Memory: {gb(pc.ram_total)} ({gb(pc.ram_free)} free now)</li>
                  {pc.disk_free !== null && <li>Free disk space for models: {gb(pc.disk_free)}</li>}
                </ul>
              ) : <p className="mt-4 flex items-center gap-2 text-muted"><Loader2 size={14} className="animate-spin" /> Looking at this PC…</p>}
              <label className="mt-4 block font-medium" htmlFor="place">Where are you? (optional)</label>
              <input id="place" maxLength={80} placeholder="Karachi, Pakistan" value={place} onChange={(e) => setPlace(e.target.value)} className={fieldCls} />
              <p className="mt-1 text-xs text-muted">For local news, weather and prices. It stays on this PC, but a web search can contain it.</p>
            </>
          )}
          {step === 1 && (
            <>
              <h2 className="text-lg font-semibold">Where are your models?</h2>
              <p className="mt-2 text-muted">Hey uses the .gguf files in this folder. If you have models already, pick their folder: no download needed.</p>
              <p className="mt-3 rounded-lg bg-panel px-3 py-2 break-all">{pc?.models_dir}</p>
              <Button className="mt-3" disabled={!!busy} onClick={pickFolder}>{busy === "folder" && <Loader2 size={14} className="animate-spin" />} Pick another folder…</Button>
              <p className="mt-3">{models.length ? `Found ${models.length} model${models.length > 1 ? "s" : ""}: ${models.map((m) => m.display_name).join(", ")}.` : "No models in this folder yet."}</p>
            </>
          )}
          {step === 2 && (
            <>
              <h2 className="text-lg font-semibold">{models.length ? "You have a model" : "Get a model"}</h2>
              {models.length ? (
                <p className="mt-2 text-muted">Hey will use {pick.display_name}. You can add more on the Models page.</p>
              ) : offers === null ? (
                <p className="mt-2 flex items-center gap-2 text-muted"><Loader2 size={14} className="animate-spin" /> Finding models that fit this PC…</p>
              ) : offers.length === 0 ? (
                <p className="mt-2 text-muted">{online ? "This PC has too little memory or free disk space for the models we tested. The Models page has smaller ones, but they are not tested." : "Hey cannot reach Hugging Face now. Add a model later on the Models page."}</p>
              ) : (
                <ul className="mt-3 space-y-2">
                  {offers.map((o) => (
                    <li key={o.file} className="flex items-center gap-3 rounded-lg border border-line p-3">
                      <span className="flex-1">{o.name} · {gb(o.size)}<span className="block text-xs text-muted">{o.why}</span></span>
                      {asked === o.file ? (
                        <Button variant="primary" onClick={() => run("dl", async () => { for (const s of sources(o)) await modelApi.download(s); setAsked(null); setNote(`Downloading ${o.name}. The Models page shows the progress. You can finish the setup now.`); })}>Download {gb(o.size)}</Button>
                      ) : <Button onClick={() => setAsked(o.file)}>Get it</Button>}
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
          {step === 3 && (
            <>
              <h2 className="text-lg font-semibold">Options</h2>
              <p className="mt-2 text-muted">You can change these later in Settings.</p>
              {(["path", "login"] as const).map((w) => {
                const on = w === "path" ? !!sys?.path : sys?.login !== "off" && !!sys;
                const label = w === "path" ? "Use hey in any terminal (adds it to your PATH)" : "Start Hey when I log in";
                return (
                  <div key={w} className="mt-3 flex items-center gap-3">
                    <span className="flex-1">{label}</span>
                    <Switch label={label} on={on} disabled={!sys || !!busy} onChange={(v) => toggle(w, v)} />
                  </div>
                );
              })}
              {vm && vm.state !== "have" && (
                <div className="mt-3 flex items-center gap-3">
                  <span className="flex-1">Speak your messages: download the voice model ({VOICE_MODELS[0].name}{vm.size ? `, ${gb(vm.size)}` : ""}){vm.state === "started" ? " – downloading" : ""}</span>
                  <Switch label="Download the voice model" on={vm.state === "started"} disabled={vm.state === "started"} onChange={() => {
                    modelApi.download({ repo: VOICE_REPO, file: VOICE_MODELS[0].file, kind: "voice" }).then(() => setVm({ ...vm, state: "started" }), (e) => setErr(String(e)));
                  }} />
                </div>
              )}
              <p className="mt-3 text-muted">The API for other apps is on, for this PC only (http://127.0.0.1).</p>
            </>
          )}
          {step === 4 && (
            <>
              <h2 className="text-lg font-semibold">Try it</h2>
              {models.length ? (
                <>
                  <p className="mt-2 text-muted">Hey asks {pick.display_name} to say hello. The first answer loads the model, which can take a minute.</p>
                  <Button className="mt-3" disabled={!!busy} onClick={test}>{busy === "test" && <Loader2 size={14} className="animate-spin" />} Send a test message</Button>
                  {answer && <p className="mt-3 rounded-lg bg-panel px-3 py-2">{answer.text}{answer.stats && <span className="mt-1 block text-xs text-muted">{answer.stats}</span>}</p>}
                </>
              ) : <p className="mt-2 text-muted">When a model is in the folder, start a chat.</p>}
            </>
          )}
          {note && <p role="status" className="mt-3 text-muted">{note}</p>}
          {err && <p role="alert" className="mt-3 text-danger">{err}</p>}
        </div>
        <div className="mt-4 flex justify-between">
          {step < STEPS.length - 1 ? <Button variant="ghost" disabled={!!busy} onClick={finish}>Skip setup</Button> : <span />}
          <div className="flex gap-2">
            {step > 0 && <Button disabled={!!busy} onClick={() => setStep(step - 1)}>Back</Button>}
            {step < STEPS.length - 1 ? <Button variant="primary" disabled={!!busy} onClick={() => setStep(step + 1)}>Next</Button> : <Button variant="primary" disabled={!!busy} onClick={finish}>Finish</Button>}
          </div>
        </div>
      </div>
    </div>
  );
}
