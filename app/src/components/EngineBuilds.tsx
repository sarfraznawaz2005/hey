import { useEffect, useState } from "react";
import { engines, type EngineBuilds as Builds, type EngineKind } from "../lib/api";
import { Row } from "./SettingsPage";
import { Button } from "./ui";

const KINDS: [EngineKind, string, string][] = [
  ["llama", "Chat engine", "llama.cpp for processor and graphics card (MIT license)."],
  ["sd", "Picture engine", "stable-diffusion.cpp, CPU build (MIT license)."],
];
const mb = (n: number) => `${Math.round(n / 1e6)} MB`;

/** Settings > Engine: check for a newer engine, update (with a test first), and go back (PLAN 9). */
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
    if (b?.[k].custom) return `Own folder: ${b[k].custom}. Hey does not update it.`;
    return checked && !b?.[k].newer ? "This is the newest build." : null;
  };
  return (
    <>
      {KINDS.map(([k, label, hint]) => (
        <Row key={k} label={label} hint={<>{hint}<span role="status" className="block">{text(k)}</span></>}>
          <span className="text-sm text-muted">{b ? (b[k].custom ? "custom" : b[k].now) : "…"}</span>
          {b?.[k].before && <Button disabled={running || !!doing} onClick={() => act(k, () => engines.rollback(k))}>Go back to {b[k].before}</Button>}
          {b?.[k].newer && !b[k].custom && b[k].before !== b[k].newest!.tag && <Button disabled={running || !!doing} onClick={() => act(k, () => engines.update(k))}>Update to {b[k].newest!.tag} ({mb(b[k].newest!.size)})</Button>}
        </Row>
      ))}
      <Row label="Engine updates" hint="Asks GitHub for newer builds. Hey tests a new build before it switches, and keeps the old one.">
        <Button disabled={running || !!doing} onClick={() => act("check", engines.check)}>{doing === "check" ? "Checking…" : "Check for updates"}</Button>
      </Row>
      {err && <p role="alert" className="py-2 text-sm text-danger">{err}</p>}
    </>
  );
}
