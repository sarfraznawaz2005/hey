import { useEffect, useState } from "react";
import { Button, Modal } from "./ui";
import { PARAMS, checkParam } from "../lib/params";
import type { Chat, ParamKey, Params } from "../lib/types";

/** Per-chat system prompt and parameters (PLAN 7.3). Empty fields use the model defaults. */
export function ChatSettings({ chat, open, onOpenChange, onSave }: { chat: Chat | null; open: boolean; onOpenChange: (o: boolean) => void; onSave: (system: string | null, params: Params) => void }) {
  const [system, setSystem] = useState("");
  const [vals, setVals] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!open) return;
    setSystem(chat?.system_prompt ?? "");
    setVals(Object.fromEntries(PARAMS.map((p) => [p.key, chat?.params[p.key]?.toString() ?? ""])));
  }, [open, chat]);
  const errors = Object.fromEntries(PARAMS.map((p) => [p.key, checkParam(p.key, vals[p.key] ?? "")]));
  const bad = Object.values(errors).some(Boolean);
  const save = () => {
    const params: Params = { ...(chat?.params.reasoning_effort ? { reasoning_effort: chat.params.reasoning_effort } : {}) };
    for (const p of PARAMS) if ((vals[p.key] ?? "").trim() !== "") params[p.key as ParamKey] = Number(vals[p.key]);
    onSave(system.trim() ? system : null, params);
    onOpenChange(false);
  };
  return (
    <Modal open={open} onOpenChange={onOpenChange} title="Chat settings" wide>
      <label className="block text-sm font-medium" htmlFor="sys">System prompt</label>
      <textarea
        id="sys"
        value={system}
        onChange={(e) => setSystem(e.target.value)}
        rows={4}
        placeholder="For example: Answer in short, simple sentences."
        className="mt-1 w-full rounded-lg border border-line px-3 py-2 text-sm outline-none focus:border-accent"
      />
      <p className="mt-4 text-sm font-medium">Parameters</p>
      <p className="text-xs text-muted">Empty uses the model default. These values are for this chat only.</p>
      <div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-3">
        {PARAMS.map((p) => (
          <div key={p.key}>
            <label htmlFor={p.key} className="flex justify-between text-xs">
              <span>{p.label}</span>
              <span className="text-muted">{p.min} to {p.max}</span>
            </label>
            <input
              id={p.key}
              type="number"
              inputMode="decimal"
              min={p.min}
              max={p.max}
              step={p.step}
              placeholder="default"
              title={p.hint}
              aria-invalid={!!errors[p.key]}
              aria-describedby={errors[p.key] ? `${p.key}-err` : undefined}
              value={vals[p.key] ?? ""}
              onChange={(e) => setVals({ ...vals, [p.key]: e.target.value })}
              className="mt-1 h-8 w-full rounded-lg border border-line px-2 text-sm outline-none focus:border-accent aria-[invalid=true]:border-danger"
            />
            {errors[p.key] && <p id={`${p.key}-err`} className="mt-0.5 text-xs text-danger">{errors[p.key]}</p>}
          </div>
        ))}
      </div>
      <div className="mt-6 flex justify-end gap-2">
        <Button onClick={() => onOpenChange(false)}>Cancel</Button>
        <Button variant="primary" disabled={bad} onClick={save}>Save</Button>
      </div>
    </Modal>
  );
}
