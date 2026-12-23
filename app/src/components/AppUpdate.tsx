import { useEffect, useState } from "react";
import { appUpdate, type AppUpdateInfo } from "../lib/api";
import { Row } from "./SettingsPage";
import { Button } from "./ui";

/** Settings > About: this version, a newer one on GitHub, and the Update button (PLAN 43). */
export function AppUpdate({ version }: { version: string }) {
  const [i, setI] = useState<AppUpdateInfo | null>(null);
  const [checking, setChecking] = useState(false);
  const [checked, setChecked] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const act = async (f: () => Promise<AppUpdateInfo>) => {
    setErr(null);
    try {
      setI(await f());
      return true;
    } catch (e) {
      setErr(String(e));
      return false;
    }
  };
  useEffect(() => { act(appUpdate.info); }, []);
  const running = !!i?.state;
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => appUpdate.info().then(setI, () => {}), 1000);
    return () => clearInterval(t);
  }, [running]);
  const check = async () => {
    setChecking(true);
    setChecked(await act(appUpdate.check));
    setChecking(false);
  };
  const r = i?.found;
  const text = i?.state === "downloading" ? `Downloading ${r?.version}: ${Math.floor((i.done / (r?.size || 1)) * 100)}%`
    : i?.state === "waiting" ? "Hey updates when the running answer is done."
    : i?.state === "closing" ? "Hey closes now and opens again with the new version."
    : r ? `Version ${r.version} is ready.`
    : checked ? "This is the newest version." : null;
  return (
    <>
      <Row label="Hey" hint={<>Runs MoE models on this PC. Chats and settings stay on this PC.<span role="status" className="block">{text}</span></>}>
        <span className="text-sm text-muted">{version}</span>
        {r ? <Button disabled={running} onClick={() => act(appUpdate.install)}>Update to {r.version} ({Math.round(r.size / 1e6)} MB)</Button>
          : <Button disabled={checking} onClick={check}>{checking ? "Checking…" : "Check for updates"}</Button>}
      </Row>
      {r?.notes && <p aria-label="What is new" className="max-h-48 overflow-y-auto border-b border-line py-3 text-xs whitespace-pre-wrap text-muted">{r.notes}</p>}
      {(err ?? i?.error) && <p role="alert" className="py-2 text-sm text-danger">{err ?? i?.error}</p>}
    </>
  );
}
