import { useEffect, useState } from "react";
import { FolderOpen, Loader2 } from "lucide-react";
import { prefs, type BackupFile } from "../lib/api";
import { Button, Confirm, gb, Modal } from "./ui";

export const when = (ms: number) => new Date(ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

/** Settings > About: pick a backup, confirm, restore (PLAN 96). After it Hey loads its windows again. */
export function RestoreBackup({ onClose }: { onClose: () => void }) {
  const [list, setList] = useState<BackupFile[] | null>(null);
  const [pick, setPick] = useState<{ path: string; name: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => { prefs.backups().then(setList, (e) => { setList([]); setErr(String(e)); }); }, []);
  const restore = async (path: string) => {
    setErr(null);
    setBusy(true);
    try {
      await prefs.restoreBackup(path);
      onClose();
    } catch (e) {
      setErr(String(e));
      setBusy(false);
    }
  };
  return (
    <>
      <Modal open onOpenChange={(o) => !o && !busy && onClose()} title="Restore a backup" wide>
        {err && <p role="alert" className="mb-3 text-sm text-danger">{err}</p>}
        {busy ? <p role="status" className="flex items-center gap-2 text-sm text-muted"><Loader2 size={14} className="animate-spin" /> Restoring…</p> : (
          <>
            {!list && <p role="status" className="text-sm text-muted">Looking for backups…</p>}
            {list?.length === 0 && <p className="text-sm text-muted">No backups in the backup folder yet.</p>}
            {!!list?.length && (
              <ul className="divide-y divide-line rounded-lg border border-line">
                {list.map((b) => (
                  <li key={b.path} className="flex items-center gap-2 px-3 py-2 text-sm" title={b.path}>
                    <span className="min-w-0 flex-1">
                      <span className="block">{when(b.made)}</span>
                      <span className="text-xs text-muted">{b.bytes < 1e6 ? "under 1 MB" : gb(b.bytes)} · {b.settings ? "chats and settings" : "chats only"}{b.undo && " · saved before a restore"}</span>
                    </span>
                    <Button aria-label={`Restore the backup of ${when(b.made)}`} onClick={() => setPick({ path: b.path, name: `the backup of ${when(b.made)}` })}>Restore</Button>
                  </li>
                ))}
              </ul>
            )}
            <div className="mt-4 flex justify-between gap-2">
              <Button onClick={() => prefs.pickBackup().then((p) => { if (p) setPick({ path: p, name: p.split(/[\\/]/).pop()! }); }, (e) => setErr(String(e)))}><FolderOpen size={14} /> Choose a file…</Button>
              <Button onClick={onClose}>Close</Button>
            </div>
          </>
        )}
      </Modal>
      <Confirm open={!!pick} onOpenChange={(o) => !o && setPick(null)} title={`Restore ${pick?.name}?`} action="Restore"
        text="Your chats and settings now are replaced. Hey saves them first, so you can go back from this list. An answer that runs now stops. Only use backups you made yourself: settings can allow tools to run without a question."
        onConfirm={() => { const p = pick!.path; setPick(null); restore(p); }} />
    </>
  );
}
