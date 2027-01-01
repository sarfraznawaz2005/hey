import { useEffect, useRef, useState } from "react";
import { Check, Download as DownloadIcon, TriangleAlert, X } from "lucide-react";
import { models as api } from "../lib/api";
import { UNCENSORED_NOTE } from "../lib/catalog";
import { groupFiles, repoTags } from "../lib/hf";
import type { HfFile, HfInfo, ModelInfo } from "../lib/types";
import { month } from "./ModelsPage";
import { Button, Chip, IconButton, sizeRange, Tag } from "./ui";

const base = (path: string) => path.split("/").pop();

/** Models the user found on Hugging Face and keeps to download later (PLAN 95). Only the repo names are saved; the facts are live. */
export function SavedModels({ repos, models, onOpen, onRemove }: { repos: string[]; models: ModelInfo[]; onOpen: (repo: string) => void; onRemove: (repo: string) => void }) {
  const [got, setGot] = useState<Record<string, { files: HfFile[]; info: HfInfo } | "error">>({});
  const asked = useRef(new Set<string>());
  useEffect(() => {
    for (const r of repos) {
      if (asked.current.has(r)) continue;
      asked.current.add(r);
      api.hfRepo(r).then((x) => setGot((g) => ({ ...g, [r]: x })), () => setGot((g) => ({ ...g, [r]: "error" })));
    }
  }, [repos]);
  if (!repos.length) return null;
  return (
    <section aria-label="Your list">
      <h2 className="text-base font-semibold">Your list</h2>
      <p className="mb-3 text-sm text-muted">Models you found on Hugging Face and kept for later.</p>
      <ul className="grid gap-3 sm:grid-cols-2">
        {repos.map((r) => {
          const x = got[r];
          const [maker, name] = r.split("/");
          const groups = typeof x === "object" ? groupFiles(x.files) : [];
          const have = groups.some((g) => !g.reader && models.some((m) => m.size_bytes === g.size && base(m.file) === base(g.files[0])));
          const uncensored = /abliterated|uncensored/i.test(r);
          return (
            <li key={r} className="flex flex-col rounded-xl border border-line p-4">
              <div className="flex items-start gap-2">
                <p className="min-w-0 flex-1 font-semibold [overflow-wrap:anywhere]">{name}</p>
                <IconButton label={`Remove ${name} from my list`} className="size-6" onClick={() => onRemove(r)}><X size={14} /></IconButton>
              </div>
              <p className="truncate text-xs text-muted">{typeof x === "object" && x.info.created ? `${month(x.info.created)} · ` : ""}{maker}</p>
              <div className="mt-1 mb-3 flex flex-1 flex-wrap content-start gap-1">
                {typeof x === "object" && repoTags(r, x.info, groups).map((t) => <Tag key={t} name={t} />)}
                <Chip>{x === undefined ? "size…" : sizeRange(groups) || "size unknown"}</Chip>
              </div>
              {uncensored && <p className="mb-3 flex items-start gap-1.5 text-xs text-warn"><TriangleAlert size={13} className="mt-0.5 shrink-0" /> {UNCENSORED_NOTE}</p>}
              <div className="flex items-center gap-3">
                <Button aria-label={`Choose a file of ${name}`} aria-haspopup="dialog" onClick={() => onOpen(r)}><DownloadIcon size={14} /> Choose a file…</Button>
                {have && <span className="inline-flex items-center gap-1 text-sm text-muted"><Check size={14} /> Installed</span>}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
