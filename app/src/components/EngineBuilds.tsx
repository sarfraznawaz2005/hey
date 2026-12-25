import { cn } from "../lib/cn";
import { useEffect, useState } from "react";
import { engines, type EngineBuilds as Builds, type EngineKind } from "../lib/api";
import { Row } from "./SettingsPage";
import { Button, fieldCls, LiveText } from "./ui";

const KINDS: [EngineKind, string, string, string][] = [
  ["llama", "Chat engine", "llama.cpp", "The Hey engine is llama.cpp with Hey's changes; updates never change it. Each \"llama.cpp\" in the list is the original without them. Take a newer llama.cpp only for a new model that does not load. (MIT license)"],
  ["sd", "Picture engine", "stable-diffusion.cpp", "stable-diffusion.cpp, CPU build (MIT license)."],
];
const mb = (n: number) => `${Math.round(n / 1e6)} MB`;

/** Settings > Engine: check for a newer engine, update (with a test first), and choose the engine (PLAN 9, 50). */
export function EngineBuilds() {
  const [b, setB] = useState<Builds | null>(null);
  const [doing, setDoing] = useState<"check" | EngineKind | null>(null);
  const [checked, setChecked] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const job = b?.job;
  const running = job?.state === "downloading" || job?.state === "testing";
  const act = async (what: "check" | EngineKind, f: () => Promise<Builds>) => {
    setErr(null);
    setDoing(what);
    try {
      setB(await f());
      if (what === "check") setChecked(true);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
    setDoing(null);
  };
  useEffect(() => { engines.info().then(setB, (e) => setErr(String(e.message ?? e))); }, []);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => engines.info().then(setB, () => {}), 1000);
    return () => clearInterval(t);
  }, [running]);
  const text = (k: EngineKind) => {
    if (job?.kind === k && job.state === "downloading") return `Downloading ${job.tag}: ${Math.floor((job.done / job.size) * 100)}%`;
    if (job?.kind === k && job.state === "testing") return `Testing ${job.tag} with your smallest model…`;
    if (job?.kind === k && job.state === "failed") return `${job.tag} was not installed, the old build stays. ${job.error}`;
    if (job?.kind === k && job.state === "done" && b?.[k].now === job.tag) return `${job.tag} passed the test and runs now.`;
    if (job?.kind === k && job.state === "done" && b?.[k].builds.includes(job.tag)) return `${job.tag} passed the test and is in the list now.`;
    if (b?.[k].custom) return `Own folder: ${b[k].custom}. Hey does not update it.`;
    return checked && !b?.[k].newer ? "This is the newest build." : null;
  };
  return (
    <>
      {KINDS.map(([k, label, name, hint]) => (
        <Row key={k} label={label} hint={<>{hint}<LiveText text={text(k)} busy={running && job.kind === k} bad={job?.kind === k && job.state === "failed"} /></>}>
          {!b || b[k].custom ? <span className="text-sm text-muted">{b ? "custom" : "…"}</span> : (
            <select aria-label={label} disabled={running || !!doing} value={b[k].now ?? ""} onChange={(e) => { const v = e.target.value || null; act(k, () => engines.pick(k, v)); }} className={cn(fieldCls, "max-w-72")}>
              <option value="">{k === "llama" ? "Hey engine" : "Built-in"} {b[k].bundled}{b[k].fast ? " (fast reading)" : ""}</option>
              {b[k].builds.map((t) => <option key={t} value={t}>{name} {t}</option>)}
            </select>
          )}
          {b?.[k].newer && !b[k].custom && !b[k].builds.includes(b[k].newest!.tag) && <Button disabled={running || !!doing} onClick={() => act(k, () => engines.update(k))}>Download {name} {b[k].newest!.tag} ({mb(b[k].newest!.size)})</Button>}
        </Row>
      ))}
      <Row label="Engine updates" hint="Asks GitHub for newer builds and tests them first. A newer llama.cpp is added to the list (3 at most, the oldest is deleted); updates never change the Hey engine.">
        <Button disabled={running || !!doing} onClick={() => act("check", engines.check)}>{doing === "check" ? "Checking…" : "Check for updates"}</Button>
      </Row>
      {err && <p role="alert" className="py-2 text-sm text-danger">{err}</p>}
    </>
  );
}
