// The test window of one model (PLAN 40).
import { useEffect, useRef, useState } from "react";
import { Brain, Check, Loader2, Minus, X } from "lucide-react";
import { Button, Modal, gb } from "./ui";
import { STEPS, counted, passed, question, runTest, saveTest, verdict, type StepResult, type TestResult } from "../lib/modeltest";
import type { ModelInfo } from "../lib/types";
import { cn } from "../lib/cn";

export const VERDICT_COLOR = { Good: "text-emerald-700", "Some weak points": "text-warn", Weak: "text-danger" };
const VERDICT_TEXT = {
  Good: "It passed all steps.",
  "Some weak points": "It works, but check its answers. Look at the failed steps below.",
  Weak: "It failed many steps. Another model is a better choice.",
};

/** `saved` = show this result first. Without it the test starts at once. */
export function ModelTest({ m, saved, notice, onClose, onSaved }: { m: ModelInfo; saved: TestResult | null; notice: (text: string) => string; onClose: () => void; onSaved: () => void }) {
  const [steps, setSteps] = useState<StepResult[]>(saved?.steps ?? []);
  const [result, setResult] = useState(saved);
  const [running, setRunning] = useState(!saved);
  const [doing, setDoing] = useState<string | null>(null);
  const [end, setEnd] = useState<string | null>(null); // why there is no full result
  const ctrl = useRef<AbortController | null>(null);

  const start = async () => {
    const c = new AbortController();
    ctrl.current = c;
    setSteps([]);
    setResult(null);
    setEnd(null);
    setRunning(true);
    try {
      const r = await runTest(m, c.signal, (_, s) => setSteps((x) => (c.signal.aborted ? x : [...x, s])), setDoing);
      if (c.signal.aborted) return;
      saveTest(m.id, r);
      setResult(r);
      onSaved();
    } catch (e) {
      if (ctrl.current !== c) return; // closed, or started again
      setEnd(c.signal.aborted ? "You stopped the test. The finished steps are below." : `The test cannot go on. ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      if (ctrl.current === c) { setRunning(false); setDoing(null); }
    }
  };
  useEffect(() => {
    if (!saved) start();
    return () => { const c = ctrl.current; ctrl.current = null; c?.abort(); };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const v = result && verdict(result);
  return (
    // Esc or a click outside while it runs = Stop: the finished steps stay on the screen.
    <Modal open onOpenChange={(o) => !o && (running ? ctrl.current?.abort() : onClose())} title={`Test ${m.display_name}`} wide>
      {running && (
        <>
          <p role="status" className="flex items-center gap-2 text-sm">
            <Loader2 size={15} className="shrink-0 animate-spin" />
            <span className="min-w-0 truncate">{doing ? notice(doing) : `Step ${Math.min(steps.length + 1, STEPS.length)} of ${STEPS.length}: ${STEPS[Math.min(steps.length, STEPS.length - 1)].name}`}</span>
          </p>
          <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-panel" role="progressbar" aria-label="Test progress" aria-valuenow={steps.length} aria-valuemin={0} aria-valuemax={STEPS.length}>
            <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${(steps.length / STEPS.length) * 100}%` }} />
          </div>
        </>
      )}
      {result && v && (
        <div data-testid="test-result">
          <p className={cn("font-semibold", VERDICT_COLOR[v])}>{v}: {passed(result)} of {counted(result)}</p>
          <p className="text-sm text-muted">{VERDICT_TEXT[v]}</p>
          <p className="mt-1 text-xs text-muted">
            {[result.tps && `Writes ${result.tps.toFixed(1)} tok/s`, result.read && `reads ${result.read.toFixed(1)} tok/s`, result.ram && `uses ${gb(result.ram)} RAM`].filter(Boolean).join(" · ")}
          </p>
        </div>
      )}
      {end && <p role="alert" className="text-sm text-warn">{end}</p>}
      <ol className="mt-4 flex flex-col gap-1">
        {STEPS.map((s, i) => {
          const r = steps[i];
          const icon = r ? (r.ok ? <Check size={15} className="text-emerald-600" aria-label="Passed" /> : r.ok === null ? <Minus size={15} className="text-muted" aria-label="Skipped" /> : r.thinking ? <Brain size={15} className="text-warn" aria-label="Needs thinking" /> : <X size={15} className="text-danger" aria-label="Failed" />)
            : running && i === steps.length ? <Loader2 size={15} className="animate-spin text-muted" aria-label="Running" /> : <span className="size-[15px]" />;
          if (!r) return <li key={s.name} className="flex items-center gap-2 px-2 py-1 text-sm text-muted">{icon} {s.name}</li>;
          return (
            <li key={s.name}>
              <details className="rounded-lg px-2 py-1 text-sm hover:bg-panel open:bg-panel">
                <summary className="flex cursor-pointer items-center gap-2">
                  <span className="shrink-0">{icon}</span> <span className="shrink-0">{s.name}</span>
                  {r.note && <span className="min-w-0 truncate text-xs text-muted">{r.note}</span>}
                </summary>
                <dl className="mt-2 mb-1 ml-6 text-xs">
                  <dt className="text-muted">Question</dt>
                  <dd className="mb-2 max-h-32 overflow-y-auto whitespace-pre-wrap">{question(s)}</dd>
                  {r.ok !== null && <><dt className="text-muted">Answer</dt><dd className="max-h-40 overflow-y-auto break-words whitespace-pre-wrap">{r.answer || "(empty)"}</dd></>}
                  {r.note && <><dt className="mt-2 text-muted">Result</dt><dd>{r.note}</dd></>}
                </dl>
              </details>
            </li>
          );
        })}
      </ol>
      <p className="mt-3 text-xs text-muted">The test checks only answers that are clearly right or wrong. It is a hint, not proof.{m.capabilities.thinking === "toggle" && " Thinking is off, like in a new chat. A failed step gets a second try with thinking on."}</p>
      <div className="mt-4 flex justify-end gap-2">
        {running ? <Button autoFocus onClick={() => ctrl.current?.abort()}>Stop</Button> : (
          <>
            <Button onClick={start}>Test again</Button>
            <Button variant="primary" onClick={onClose}>Close</Button>
          </>
        )}
      </div>
    </Modal>
  );
}
