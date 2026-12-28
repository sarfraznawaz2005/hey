import { useEffect, useState } from "react";
import { Button, Confirm, fieldCls, Modal } from "./ui";
import { cn } from "../lib/cn";
import { PARAMS, checkParam } from "../lib/params";
import type { Chat, ParamKey, Params } from "../lib/types";

/** Per-chat system prompt and parameters (PLAN 7.3). Empty fields use the model defaults. */
export function ChatSettings({ chat, roles, onRole, started, open, onOpenChange, onSave }: { chat: Chat | null; roles: Record<string, string>; /** Saves a role; null deletes it. */ onRole: (name: string, text: string | null) => void; started: boolean; open: boolean; onOpenChange: (o: boolean) => void; onSave: (system: string | null, params: Params) => void }) {
  const [system, setSystem] = useState("");
  const [name, setName] = useState("");
  const [deleting, setDeleting] = useState(false);
  const [vals, setVals] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!open) return;
    setSystem(chat?.system_prompt ?? "");
    setName(Object.keys(roles).find((r) => roles[r] === chat?.system_prompt) ?? "");
    setVals(Object.fromEntries(PARAMS.map((p) => [p.key, chat?.params[p.key]?.toString() ?? ""])));
  }, [open, chat]); // eslint-disable-line react-hooks/exhaustive-deps
  const errors = Object.fromEntries(PARAMS.map((p) => [p.key, checkParam(p.key, vals[p.key] ?? "")]));
  const bad = Object.values(errors).some(Boolean);
  const save = () => {
    const params: Params = { ...(chat?.params.reasoning_effort ? { reasoning_effort: chat.params.reasoning_effort } : {}), ...(chat?.params.gpu ? { gpu: chat.params.gpu } : {}) };
    for (const p of PARAMS) if ((vals[p.key] ?? "").trim() !== "") params[p.key as ParamKey] = Number(vals[p.key]);
    onSave(system.trim() ? system : null, params);
    onOpenChange(false);
  };
  return (
    <Modal open={open} onOpenChange={onOpenChange} title="Chat settings" wide>
      <div className="flex items-end justify-between gap-2">
        <label className="text-sm font-medium" htmlFor="sys">Instructions for the model (system prompt)</label>
        {Object.keys(roles).length > 0 && (
          <select aria-label="Saved role" value={roles[name] !== undefined ? name : ""} onChange={(e) => { setName(e.target.value); setSystem(roles[e.target.value] ?? ""); }} className={cn(fieldCls, "max-w-48")}>
            <option value="">No role</option>
            {Object.keys(roles).map((r) => <option key={r}>{r}</option>)}
          </select>
        )}
      </div>
      <textarea
        id="sys"
        value={system}
        onChange={(e) => setSystem(e.target.value)}
        rows={4}
        placeholder="For example: Answer in short, simple sentences."
        className="mt-1 w-full rounded-lg border border-line px-3 py-2 text-sm outline-none focus:border-accent"
      />
      <div className="mt-1 flex flex-wrap items-center gap-2">
        <input aria-label="Role name" placeholder="Name, for example Translator" maxLength={40} value={name} onChange={(e) => setName(e.target.value)} className={cn(fieldCls, "min-w-0 flex-1")} />
        <Button disabled={!name.trim() || !system.trim() || roles[name.trim()] === system.trim()} onClick={() => onRole(name.trim(), system.trim())}>Save as role</Button>
        {roles[name] !== undefined && <Button onClick={() => setDeleting(true)}>Delete role</Button>}
      </div>
      <p className="mt-1 text-xs text-muted">Save the instructions as a role to pick them in any new chat.{started && " A change here makes the model read this whole chat again, once."}</p>
      <Confirm open={deleting} onOpenChange={setDeleting} title={`Delete the role "${name}"?`} text="Chats that use it keep their instructions. You cannot undo this." action="Delete" onConfirm={() => { onRole(name, null); setName(""); }} />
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
