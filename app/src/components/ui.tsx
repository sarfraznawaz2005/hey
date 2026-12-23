// Small shadcn-style parts on Radix primitives (accessible dialogs, menus, tooltips).
import { Dialog, Tooltip } from "radix-ui";
import { X } from "lucide-react";
import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { cn } from "../lib/cn";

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

export function Modal({ open, onOpenChange, title, children, wide }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; children: ReactNode; wide?: boolean }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-40 bg-black/25" />
        <Dialog.Content
          aria-describedby={undefined}
          className={cn("fixed top-1/2 left-1/2 z-50 max-h-[85vh] w-[92vw] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl bg-bg p-6 shadow-soft", wide ? "max-w-xl" : "max-w-md")}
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

export const gb = (b: number) => (b < 1e9 ? `${Math.round(b / 1e6)} MB` : `${(b / 1e9).toFixed(1)} GB`);

export function Chip({ children, warn, accent }: { children: ReactNode; warn?: boolean; accent?: boolean }) {
  return <span className={cn("rounded px-1.5 py-0.5 text-[11px] leading-none", warn ? "bg-warn-soft text-warn" : accent ? "bg-accent-soft text-accent" : "bg-panel text-muted")}>{children}</span>;
}
