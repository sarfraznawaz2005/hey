// Settings > Engine: Hey's engine against the newest llama.cpp on this PC (PLAN 68).
import { useEffect, useState } from "react";
import { engines, type Compare } from "../lib/api";
import { Row } from "./SettingsPage";
import { Button, LiveText } from "./ui";

const median = (v: number[]) => { const s = [...v].sort((a, b) => a - b), n = s.length; return (s[(n - 1) >> 1] + s[n >> 1]) / 2; };

function verdict(what: string, [hey, llama]: [number[], number[]], faster: "hey" | "llama" | null, name: string) {
  if (!faster) return `${what}: no clear difference.`;
  const ratio = median(hey) / median(llama);
  const more = Math.round(((faster === "hey" ? ratio : 1 / ratio) - 1) * 100);
  return `${what} is ${more}% faster with ${faster === "hey" ? "the Hey engine" : name}.`;
}

export function EngineCompare() {
  const [c, setC] = useState<Compare | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const running = c?.state === "running";
  const act = (f: () => Promise<Compare | null>) => { setErr(null); f().then(setC, (e) => setErr(e instanceof Error ? e.message : String(e))); };
  useEffect(() => act(engines.compared), []);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => engines.compared().then(setC, () => {}), 1000);
    return () => clearInterval(t);
  }, [running]);
  const llama = `llama.cpp ${c?.llama ?? ""}`;
  const both = !!c && c.read.every((v) => v.length > 0);
  const text = running ? `Comparing with ${c.model}: round ${Math.min(c.done + 1, c.total)} of ${c.total}…` : c?.state === "stopped" ? "You stopped the comparison." : c?.state === "failed" ? c.error : null;
  return (
    <>
      <Row label="Compare engines" hint={<>Measures how fast the Hey engine and the newest llama.cpp on this PC read and write. It uses the loaded model, or else your smallest one, and takes 5 minutes at most. Chats wait until it ends. For a fair result, do not use other heavy apps meanwhile.<LiveText text={text} busy={running} bad={c?.state === "failed"} /></>}>
        {running ? <Button onClick={() => act(engines.compareStop)}>Stop</Button> : <Button onClick={() => act(engines.compare)}>{c ? "Compare again" : "Compare engines"}</Button>}
      </Row>
      {err && <p role="alert" className="py-2 text-sm text-danger">{err}</p>}
      {!running && both && (
        <div className="border-b border-line py-3 text-sm">
          <table className="w-full text-left">
            <caption className="pb-2 text-left text-xs text-muted">Tokens per second with {c.model}, middle value of {c.read[1].length} rounds. More is better.</caption>
            <thead className="text-xs text-muted"><tr><th className="py-1 font-medium">Engine</th><th className="font-medium">Reading</th><th className="font-medium">Writing</th></tr></thead>
            <tbody>
              {["Hey engine", llama].map((name, i) => (
                <tr key={name} className="border-t border-line"><td className="py-1.5">{name}</td><td>{median(c.read[i]).toFixed(1)}</td><td>{median(c.write[i]).toFixed(1)}</td></tr>
              ))}
            </tbody>
          </table>
          <p className="mt-2">{verdict("Reading", c.read, c.read_faster, llama)} {verdict("Writing", c.write, c.write_faster, llama)}</p>
          {c.equal && <p className="mt-1 text-xs text-muted">Hey's own fast reading does not run on this PC (another processor, or a graphics card does the work), so both engines can be equal.</p>}
        </div>
      )}
    </>
  );
}
