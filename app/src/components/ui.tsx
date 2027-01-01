// Small shadcn-style parts on Radix primitives (accessible dialogs, menus, tooltips).
import { Dialog, Tooltip } from "radix-ui";
import { Loader2, X } from "lucide-react";
import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { cn } from "../lib/cn";
import { slowDense, type HfGroup } from "../lib/hf";

type Variant = "primary" | "outline" | "ghost" | "danger";
const variants: Record<Variant, string> = {
  primary: "bg-accent text-white hover:bg-accent-hover",
  outline: "border border-line bg-bg hover:bg-panel",
  ghost: "hover:bg-hover",
  danger: "bg-danger text-white hover:opacity-90",
};

export const Button = forwardRef<HTMLButtonElement, ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant }>(
  ({ variant = "outline", className, ...p }, ref) => (
    <button
      ref={ref}
      className={cn("inline-flex h-8 items-center justify-center gap-2 rounded-lg px-3 text-sm font-medium transition-colors disabled:pointer-events-none disabled:opacity-45", variants[variant], className)}
      {...p}
    />
  ),
);

export function Tip({ text, children, side = "top" }: { text: string; children: ReactNode; side?: "top" | "bottom" | "right" | "left" }) {
  return (
    <Tooltip.Root delayDuration={400}>
      <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content side={side} sideOffset={6} className="z-50 max-w-64 rounded-md bg-ink px-2 py-1 text-xs text-white shadow-soft">
          {text}
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

/** Icon-only button: the label is both the tooltip and the accessible name. */
export const IconButton = forwardRef<HTMLButtonElement, ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean }>(
  ({ label, active, className, ...p }, ref) => {
    const btn = (
      <button
        ref={ref}
        aria-label={label}
        aria-pressed={active}
        className={cn("inline-flex size-8 shrink-0 items-center justify-center rounded-lg text-muted transition-colors hover:bg-hover hover:text-ink disabled:opacity-40", active && "bg-accent-soft text-accent", className)}
        {...p}
      />
    );
    // A disabled button gets no hover events; wrap it so the tooltip still shows why.
    return <Tip text={label}>{p.disabled ? <span tabIndex={0} role="group" aria-label={label}>{btn}</span> : btn}</Tip>;
  },
);

export function Modal({ open, onOpenChange, title, children, wide, big }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; children: ReactNode; wide?: boolean; big?: boolean }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-40 bg-black/25" />
        <Dialog.Content
          aria-describedby={undefined}
          // Not on the Close button: its tooltip would open and take the first Esc.
          onOpenAutoFocus={(e) => { e.preventDefault(); (e.currentTarget as HTMLElement).focus(); }}
          className={cn("fixed top-1/2 left-1/2 z-50 max-h-[85vh] w-[92vw] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl bg-bg p-6 shadow-soft outline-none", big ? "max-w-5xl" : wide ? "max-w-xl" : "max-w-md")}
        >
          <div className="mb-4 flex items-center justify-between">
            <Dialog.Title className="text-base font-semibold">{title}</Dialog.Title>
            <Dialog.Close asChild>
              <IconButton label="Close">
                <X size={16} />
              </IconButton>
            </Dialog.Close>
          </div>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export function Confirm({ open, onOpenChange, title, text, action, onConfirm, children }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; text: string; action: string; onConfirm: () => void; children?: ReactNode }) {
  return (
    <Modal open={open} onOpenChange={onOpenChange} title={title}>
      <p className="text-sm text-muted">{text}</p>
      {children}
      <div className="mt-6 flex justify-end gap-2">
        <Button onClick={() => onOpenChange(false)}>Cancel</Button>
        <Button variant="danger" autoFocus onClick={() => { onOpenChange(false); onConfirm(); }}>
          {action}
        </Button>
      </div>
    </Modal>
  );
}

/** Text that changes while Hey works: a coloured box, so it is not read as part of the fixed hint above it. */
export function LiveText({ text, busy, bad }: { text: string | null; busy?: boolean; bad?: boolean }) {
  return (
    <span role="status" className="block">
      {text && (
        <span className={cn("mt-2 inline-flex items-center gap-1.5 rounded-md px-2 py-1 font-medium", bad ? "bg-danger-soft text-danger" : "bg-accent-soft text-accent")}>
          {busy && <Loader2 size={13} className="shrink-0 animate-spin" />}{text}
        </span>
      )}
    </span>
  );
}

/** One look for text boxes and dropdowns, and one for menus. */
export const fieldCls = "h-8 rounded-lg border border-line bg-bg px-2 text-sm outline-none focus:border-accent";
export const menuCls = "z-50 rounded-lg border border-line bg-bg p-1 shadow-soft";
export const itemCls = "flex items-center gap-2 rounded-md px-2 py-1.5 text-sm outline-none data-[disabled]:opacity-45 data-[highlighted]:bg-panel";

export function Switch({ label, on, onChange, disabled }: { label: string; on: boolean; onChange: (on: boolean) => void; disabled?: boolean }) {
  return (
    <button role="switch" aria-checked={on} aria-label={label} disabled={disabled} onClick={() => onChange(!on)}
      className={cn("relative h-5 w-9 rounded-full transition-colors disabled:opacity-50", on ? "bg-accent" : "bg-line")}>
      <span className={cn("absolute top-0.5 size-4 rounded-full bg-white shadow transition-[left]", on ? "left-4.5" : "left-0.5")} />
    </button>
  );
}

export const gb = (b: number) => (b < 1e9 ? `${Math.round(b / 1e6)} MB` : `${(b / 1e9).toFixed(1)} GB`);

/** "4.1 GB to 25.1 GB": the model files of a repo, without the image readers. Empty: no model file. */
export const sizeRange = (groups: HfGroup[]) => {
  const s = groups.filter((g) => !g.reader).map((g) => g.size);
  return !s.length ? "" : s.length === 1 ? gb(s[0]) : `${gb(s[0])} to ${gb(s.at(-1)!)}`;
};

export function Chip({ children, warn, accent }: { children: ReactNode; warn?: boolean; accent?: boolean }) {
  return <span className={cn("rounded px-1.5 py-0.5 text-[11px] leading-none", warn ? "bg-warn-soft text-warn" : accent ? "bg-accent-soft text-accent" : "bg-panel text-muted")}>{children}</span>;
}

/** Fixed colors, the same on every card, so a user learns them once. Other tags are grey. */
const TAG_COLORS: Record<string, string> = {
  MoE: "bg-indigo-100 text-indigo-800",
  Tested: "bg-accent-soft text-accent",
  General: "bg-slate-100 text-slate-700",
  Coding: "bg-sky-100 text-sky-800",
  Vision: "bg-violet-100 text-violet-800",
  Thinking: "bg-teal-100 text-teal-800",
  Fastest: "bg-emerald-100 text-emerald-800",
  "Works with Hey": "bg-emerald-100 text-emerald-800",
  Tools: "bg-pink-100 text-pink-800",
  Uncensored: "bg-orange-100 text-orange-800",
};

export function Tag({ name, children }: { name: string; children?: ReactNode }) {
  return <span className={cn("rounded px-1.5 py-0.5 text-[11px] leading-none", TAG_COLORS[name] ?? "bg-panel text-muted")}>{children ?? name}</span>;
}

/** Can Hey's engine load this type of model? Nothing when Hey cannot say. It says nothing about the answers. */
export function WorksTag({ known, unsure, tooBig }: { known?: boolean | null; unsure?: boolean; tooBig?: boolean }) {
  if (unsure) return <Chip warn>May not load</Chip>;
  if (tooBig && known !== false) return <Chip warn>Too big for this PC</Chip>;
  if (known) return <Tag name="Works with Hey" />;
  return known === false ? <Chip warn>Will not load</Chip> : null;
}

/** "MoE", or what it means when a model is not. */
export function MoeTag({ moe, size, tps }: { moe: boolean; size: number | null; tps?: number | null }) {
  if (moe) return <Tag name="MoE" />;
  return slowDense({ moe, size, tps }) ? <Chip warn>Not MoE: slow</Chip> : <Chip>Not MoE</Chip>;
}
