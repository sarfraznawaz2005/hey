import { useState } from "react";
import { DropdownMenu } from "radix-ui";
import { Boxes, FileUp, Settings, MoreHorizontal, Pin, PinOff, Pencil, Plus, Search, Trash2 } from "lucide-react";
import { Button } from "./ui";
import { dayGroup } from "../lib/chat";
import type { Chat } from "../lib/types";
import { cn } from "../lib/cn";

type Props = {
  chats: Chat[];
  currentId: number | null;
  query: string;
  onQuery: (q: string) => void;
  onOpen: (id: number) => void;
  onNew: () => void;
  onPin: (c: Chat) => void;
  onRename: (c: Chat, title: string) => void;
  onDelete: (c: Chat) => void;
  onImport: (file: File) => void;
  searchRef: React.RefObject<HTMLInputElement | null>;
  /** Full window only: opens the Models page. */
  onModels?: () => void;
  onSettings?: () => void;
  page?: string;
};

const itemCls = "flex items-center gap-2 rounded-md px-2 py-1.5 text-sm outline-none data-[highlighted]:bg-panel";

export function Sidebar({ chats, currentId, query, onQuery, onOpen, onNew, onPin, onRename, onDelete, onImport, searchRef, onModels, onSettings, page }: Props) {
  const [renaming, setRenaming] = useState<{ id: number; title: string } | null>(null);
  const groups: [string, Chat[]][] = [];
  for (const c of chats) {
    const g = c.pinned ? "Pinned" : dayGroup(c.updated_at);
    const last = groups[groups.length - 1];
    if (last?.[0] === g) last[1].push(c);
    else groups.push([g, [c]]);
  }
  return (
    <aside className="flex h-full w-64 shrink-0 flex-col border-r border-line bg-panel" aria-label="Chats">
      <div className="p-3">
        <Button variant="primary" className="w-full" onClick={onNew}>
          <Plus size={16} /> New chat
        </Button>
        <div className="relative mt-3">
          <Search size={14} className="absolute top-1/2 left-2.5 -translate-y-1/2 text-muted" />
          <input
            ref={searchRef}
            type="search"
            aria-label="Search chats (Ctrl+K)"
            placeholder="Search chats  Ctrl+K"
            value={query}
            onChange={(e) => onQuery(e.target.value)}
            className="h-8 w-full rounded-lg border border-line bg-bg pr-2 pl-8 text-sm outline-none focus:border-accent"
          />
        </div>
      </div>
      <nav className="flex-1 overflow-y-auto px-2 pb-2">
        {chats.length === 0 && <p className="px-2 py-4 text-sm text-muted">{query ? "No chat has these words." : "No chats yet."}</p>}
        {groups.map(([name, list]) => (
          <section key={name} className="mb-3">
            <h2 className="px-2 py-1 text-xs font-medium text-muted">{name}</h2>
            <ul>
              {list.map((c) => (
                <li key={c.id} className="group relative">
                  {renaming?.id === c.id ? (
                    <input
                      autoFocus
                      aria-label="Chat name"
                      value={renaming.title}
                      onChange={(e) => setRenaming({ id: c.id, title: e.target.value })}
                      onBlur={() => { if (renaming.title.trim()) onRename(c, renaming.title.trim()); setRenaming(null); }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                        if (e.key === "Escape") setRenaming(null);
                      }}
                      className="h-8 w-full rounded-lg border border-accent bg-bg px-2 text-sm outline-none"
                    />
                  ) : (
                    <button
                      onClick={() => onOpen(c.id)}
                      aria-current={c.id === currentId && (!page || page === "chat") ? "page" : undefined}
                      className={cn("flex h-8 w-full items-center gap-1.5 rounded-lg px-2 pr-8 text-left text-sm hover:bg-hover", c.id === currentId && (!page || page === "chat") && "bg-hover font-medium")}
                    >
                      {c.pinned && <Pin size={12} className="shrink-0 text-muted" />}
                      <span className="truncate">{c.title}</span>
                      {c.source === "cli" && <span title="Made with the hey command" className="shrink-0 rounded bg-panel px-1 text-[10px] leading-4 text-muted">CLI</span>}
                    </button>
                  )}
                  {renaming?.id !== c.id && (
                    <DropdownMenu.Root>
                      <DropdownMenu.Trigger asChild>
                        <button aria-label={`Actions for ${c.title}`} className="absolute top-1 right-1 inline-flex size-6 items-center justify-center rounded-md text-muted opacity-0 group-hover:opacity-100 hover:bg-bg focus:opacity-100 data-[state=open]:opacity-100">
                          <MoreHorizontal size={14} />
                        </button>
                      </DropdownMenu.Trigger>
                      <DropdownMenu.Portal>
                        <DropdownMenu.Content align="start" sideOffset={4} className="z-50 w-40 rounded-lg border border-line bg-bg p-1 shadow-soft">
                          <DropdownMenu.Item className={itemCls} onSelect={() => onPin(c)}>
                            {c.pinned ? <PinOff size={14} /> : <Pin size={14} />} {c.pinned ? "Unpin" : "Pin"}
                          </DropdownMenu.Item>
                          <DropdownMenu.Item className={itemCls} onSelect={() => setRenaming({ id: c.id, title: c.title })}>
                            <Pencil size={14} /> Rename
                          </DropdownMenu.Item>
                          <DropdownMenu.Item className={cn(itemCls, "text-danger")} onSelect={() => onDelete(c)}>
                            <Trash2 size={14} /> Delete
                          </DropdownMenu.Item>
                        </DropdownMenu.Content>
                      </DropdownMenu.Portal>
                    </DropdownMenu.Root>
                  )}
                </li>
              ))}
            </ul>
          </section>
        ))}
      </nav>
      {onModels && (
        <button onClick={onModels} aria-current={page === "models" ? "page" : undefined} className={cn("mx-2 mt-2 flex h-8 items-center gap-2 rounded-lg px-2 text-sm text-muted hover:bg-hover hover:text-ink", page === "models" && "bg-hover font-medium text-ink")}>
          <Boxes size={14} /> Models
        </button>
      )}
      {onSettings && (
        <button onClick={onSettings} aria-current={page === "settings" ? "page" : undefined} className={cn("mx-2 mb-2 flex h-8 items-center gap-2 rounded-lg px-2 text-sm text-muted hover:bg-hover hover:text-ink", page === "settings" && "bg-hover font-medium text-ink")}>
          <Settings size={14} /> Settings
        </button>
      )}
      <label className="m-2 flex h-8 cursor-pointer items-center gap-2 rounded-lg px-2 text-sm text-muted outline-accent hover:bg-hover hover:text-ink has-[:focus-visible]:outline-2">
        <FileUp size={14} /> Import chat (Hey JSON)
        <input
          type="file"
          accept=".json,application/json"
          className="sr-only"
          onChange={(e) => { const f = e.target.files?.[0]; if (f) onImport(f); e.target.value = ""; }}
        />
      </label>
    </aside>
  );
}
