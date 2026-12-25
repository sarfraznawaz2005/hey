import { useState } from "react";
import { DropdownMenu } from "radix-ui";
import { Boxes, CircleHelp, Loader2, Settings, MoreHorizontal, Pencil, Plus, Search, Star, Trash2 } from "lucide-react";
import { Button, IconButton, itemCls, menuCls } from "./ui";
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
  onStar: (c: Chat) => void;
  onRename: (c: Chat, title: string) => void;
  onDelete: (c: Chat) => void;
  /** Not while an answer is written: it is saved in one of these chats. */
  onDeleteAll?: (chats: Chat[]) => void;
  /** An answer is written: a new chat must wait. */
  busy: boolean;
  /** A tool of the running answer waits for a yes or no. */
  asking?: boolean;
  searchRef: React.RefObject<HTMLInputElement | null>;
  /** Full window only: opens the Models page. */
  onModels?: () => void;
  onSettings?: () => void;
  page?: string;
};

export function Sidebar({ chats, currentId, query, onQuery, onOpen, onNew, onStar, onRename, onDelete, onDeleteAll, busy, asking, searchRef, onModels, onSettings, page }: Props) {
  const [renaming, setRenaming] = useState<{ id: number; title: string } | null>(null);
  const plain = chats.filter((c) => !c.pinned);
  const groups: [string, Chat[]][] = [];
  for (const c of chats) {
    const g = c.pinned ? "Starred" : dayGroup(c.updated_at);
    const last = groups[groups.length - 1];
    if (last?.[0] === g) last[1].push(c);
    else groups.push([g, [c]]);
  }
  return (
    <aside className="flex h-full w-64 shrink-0 flex-col border-r border-line bg-panel" aria-label="Chats">
      <div className="p-3">
        <Button variant="primary" className="w-full" disabled={busy} title={busy ? "Wait for the answer, or stop it first" : undefined} onClick={onNew}>
          <Plus size={16} /> New chat
        </Button>
        <div className="mt-3 flex items-center gap-1">
        <div className="relative flex-1">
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
        <IconButton label="Delete all chats without a star" disabled={!!query || !plain.length || !onDeleteAll} onClick={() => onDeleteAll?.(plain)}><Trash2 size={14} /></IconButton>
        </div>
      </div>
      <nav className="flex-1 overflow-y-auto px-2 pb-2">
        {chats.length === 0 && <p className="px-2 py-4 text-sm text-muted">{query ? "No chat has these words." : "No chats yet."}</p>}
        {groups.map(([name, list]) => (
          <section key={name} className={cn("mb-3", name === "Starred" && groups.length > 1 && "border-b border-line pb-1")}>
            <h2 className="mx-2 mb-1 py-1 text-xs font-semibold text-accent">{name}</h2>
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
                      <span className="truncate">{c.title}</span>
                      {busy && c.id === currentId && (asking
                        ? <CircleHelp size={14} role="img" aria-label="Hey waits for your answer" className="ml-auto shrink-0 text-warn" />
                        : <Loader2 size={14} role="img" aria-label="Hey is working" className="ml-auto shrink-0 animate-spin text-accent" />)}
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
                        <DropdownMenu.Content align="start" sideOffset={4} className={cn(menuCls, "w-40")}>
                          <DropdownMenu.Item className={itemCls} onSelect={() => onStar(c)}>
                            <Star size={14} fill={c.pinned ? "currentColor" : "none"} className={cn(c.pinned && "text-accent")} /> {c.pinned ? "Remove the star" : "Star"}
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
      {(onModels || onSettings) && (
        <div className="flex justify-between border-t border-line p-2">
          {onModels && (
            <button onClick={onModels} aria-current={page === "models" ? "page" : undefined} className={cn("flex h-8 items-center gap-2 rounded-lg px-2 text-sm text-muted hover:bg-hover hover:text-ink", page === "models" && "bg-hover font-medium text-ink")}>
              <Boxes size={14} /> Models
            </button>
          )}
          {onSettings && (
            <button onClick={onSettings} aria-current={page === "settings" ? "page" : undefined} className={cn("flex h-8 items-center gap-2 rounded-lg px-2 text-sm text-muted hover:bg-hover hover:text-ink", page === "settings" && "bg-hover font-medium text-ink")}>
              <Settings size={14} /> Settings
            </button>
          )}
        </div>
      )}
    </aside>
  );
}
