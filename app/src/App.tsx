import { cn } from "./lib/cn";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { DropdownMenu, Tooltip } from "radix-ui";
import { AlertCircle, ArrowDown, ArrowUp, Copy, Download, Info, Loader2, Maximize2, Menu, MoreHorizontal, Pin, RotateCw, SquarePen, X } from "lucide-react";
import { Sidebar } from "./components/Sidebar";
import { MessageItem } from "./components/MessageItem";
import { Composer, dropDraft } from "./components/Composer";
import { stopReading } from "./lib/speech";
import { ChatSettings } from "./components/ChatSettings";
import { ModelsPage } from "./components/ModelsPage";
import { SettingsPage } from "./components/SettingsPage";
import { Onboarding } from "./components/Onboarding";
import { fieldCls, Button, Confirm, gb, IconButton, itemCls, menuCls } from "./components/ui";
import { ApiError, chatStream, connect, db, engineStatus, images, listModels, models as modelApi, onEvent, prefs, saveFile, tools, win, type ImageJob, type ImageModel, type ToolAsk } from "./lib/api";
import { promptSoFar, IMAGE_NOTE, IMAGE_TOOL, imageArgs, imageCommand, pictureLinks, wantsPicture } from "./lib/images";
import { LivePicture } from "./components/MessageItem";
import { addCallDelta, AGAIN, callMessage, isFailure, netQuery, offersSearch, shortSteps, type ToolCall, webDenied, ANSWER_NOW, DEEPER, FOUND } from "./lib/tools";
import { buildBody, flowOf, QUICK_READ, type SlowRead, slowRead, splitAttachments, statsFrom, thinkLevel, type ThinkLevel, thoughtSoFar, timeLeft, titleFrom, took, withDefaultThink } from "./lib/chat";
import { isUncensored } from "./lib/catalog";
import { slowDense } from "./lib/hf";
import { fileName, toMarkdown, toText } from "./lib/exporters";
import type { Chat, Done, Message, ModelInfo, Params, ChatPatch } from "./lib/types";

const draft = (model: string | null): Chat => ({ id: 0, title: "New chat", model, system_prompt: null, params: {}, thinking: null, pinned: false, created_at: 0, updated_at: 0 });

type Mode = { kind: "new" } | { kind: "regen"; target: Message } | { kind: "continue"; target: Message };
type Live = { msg: Message; notice: string | null; since: number; read?: SlowRead; picture?: { prompt: string; job: ImageJob | null } };
type PictureOpts = { size?: string; n?: number; seed?: number };
/** What a message keeps about a picture (PLAN 15.2: prompt, seed and settings are saved with the chat). */
const pictureMeta = (j: ImageJob) => ({ prompt: j.ask.prompt, seed: j.ask.seed, steps: j.ask.steps, size: `${j.ask.width}x${j.ask.height}`, model: j.ask.model, seconds: j.seconds, files: j.files.length });
const NO_TOOLS_NOTE = "This model cannot use tools, so Hey used your message as the picture prompt.";
const WEB_TOOLS = ["web_search", "web_fetch"];
const toolName = (t: unknown) => (t as { function?: { name?: string } }).function?.name ?? "";
const NO_NET_NOTE = "The PC has no internet now, so there are no web tools: say so when asked for live information.";
const BUSY = "Hey is still writing an answer. Wait for it, or stop it first.";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
type ErrorCard = { message: string; retry: () => void; loadAnyway?: () => void };

/** `card`: the model does not fit on the graphics card; the user chooses once for the chat. */
function ErrorBox({ message, retry, loadAnyway, card }: { message: string; retry?: () => void; loadAnyway?: () => void; card?: (gpu: "on" | "off") => void }) {
  if (card) {
    return (
      <div role="alert" className="rounded-xl border border-warn/30 bg-warn-soft p-4 text-sm text-warn">
        <p className="flex items-start gap-2 [overflow-wrap:anywhere]"><AlertCircle size={16} className="mt-0.5 shrink-0" /> {message}</p>
        <div className="mt-3 flex gap-2">
          <Button variant="primary" onClick={() => card("off")}>Run without GPU</Button>
          <Button onClick={() => card("on")}>Run anyway</Button>
        </div>
        <p className="mt-2 text-xs">Recommended: Run without GPU. A model that does not fit on the card is usually faster on the processor. Hey keeps your choice for this chat.</p>
      </div>
    );
  }
  return (
    <div role="alert" className="rounded-xl border border-danger/30 bg-danger-soft p-4 text-sm text-danger">
      <p className="flex items-start gap-2 [overflow-wrap:anywhere]"><AlertCircle size={16} className="mt-0.5 shrink-0" /> {message}</p>
      {retry && (
        <div className="mt-3 flex gap-2">
          <Button onClick={retry}><RotateCw size={14} /> Retry</Button>
          {loadAnyway && <Button variant="danger" onClick={loadAnyway}>Load anyway</Button>}
        </div>
      )}
      {loadAnyway && <p className="mt-2 text-xs">Load anyway can make Windows slow or close other apps if RAM runs out.</p>}
    </div>
  );
}

const EXAMPLES = ["Explain how rain forms", "PowerShell: list big files in Downloads", "3 ideas for a quick dinner", "What is top news today"];
/** "loading model x, about 40 s" -> friendly text with the display name. */
function noticeText(n: string, models: ModelInfo[], secs: number): string {
  const name = (id: string) => models.find((m) => m.id === id)?.display_name ?? id;
  const load = /^loading model (\S+), (?:about (\d+) s|\d+ s of about (\d+) s)/.exec(n);
  if (load) return `Loading ${name(load[1])}… usually about ${load[2] ?? load[3]} s · ${secs} s`;
  const wait = /^waiting for (\S+) to finish/.exec(n);
  if (wait) return `Waiting for ${name(wait[1])} to finish another answer… ${secs} s`;
  return n;
}

/** What a tool does, while it runs. */
function toolNotice(name: string, args: string): string {
  let a: Record<string, unknown> = {};
  try { a = JSON.parse(args) ?? {}; } catch { /* Rust tells the model about bad arguments */ }
  if (name === "web_search") return `Searching the web for "${a.query ?? ""}"…`;
  if (name === "web_fetch") return `Opening ${a.url ?? "the page"}…`;
  return `Running ${name}…`;
}

/** Engine messages name a model by its file ('granite-4.0-...'): show its friendly name. */
const friendly = (text: string, models: ModelInfo[]) => models.reduce((t, m) => t.replaceAll(`'${m.id}'`, `'${m.display_name}'`), text);

/** The quick window (PLAN 8.2) runs this same app with a compact layout. */
const isQuick = () => {
  try {
    return win.label() === "quick";
  } catch {
    return false; // not inside Tauri (tests)
  }
};

export default function App() {
  const [quick] = useState(isQuick);
  const [navOpen, setNavOpen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [chats, setChats] = useState<Chat[]>([]);
  const [query, setQuery] = useState("");
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [imageModels, setImageModels] = useState<ImageModel[]>([]);
  const [imagesDir, setImagesDir] = useState("");
  const [cur, setCur] = useState<{ chat: Chat; msgs: Message[] }>({ chat: draft(null), msgs: [] });
  const [live, setLive] = useState<Live | null>(null);
  const [error, setError] = useState<ErrorCard | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [banner, setBanner] = useState<string | null>(null);
  /** Another app has the API port, so Hey took a different one. */
  const [ported, setPorted] = useState<{ port: number; wanted: number; user: string } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [toDelete, setToDelete] = useState<Chat | null>(null);
  const [allToDelete, setAllToDelete] = useState<Chat[]>([]);
  const [msgToDelete, setMsgToDelete] = useState<Message | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [ram, setRam] = useState<string | null>(null);
  const [view, setView] = useState<"chat" | "models" | "settings">("chat");
  const [settingsPage, setSettingsPage] = useState<"General" | "Voice" | "Images">("General");
  const [askDelete, setAskDelete] = useState(true);
  /** Saved instructions by name. */
  /** Where the user is (a setting): the model gets it in every chat. */
  const [place, setPlace] = useState("");
  const [brief, setBrief] = useState(false); // the Short answers button: for this chat only, never saved
  const [roles, setRoles] = useState<Record<string, string>>({});
  const [newThink, setNewThink] = useState<ThinkLevel>("off");
  const [moved, setMoved] = useState(false);
  const [onboard, setOnboard] = useState(false);
  const [nonMoe, setNonMoe] = useState<{ m: ModelInfo; then: () => void } | null>(null);
  const [, tick] = useState(0);
  // Tools switch (PLAN 22): one setting for all chats and both windows.
  const [globalTools, setGlobalTools] = useState(false);
  // Globe button (PLAN 23): web_search and web_fetch without the wrench. On by default.
  const [globalWeb, setGlobalWeb] = useState(true);
  // Uncensored models start with no tools: the tool JSON in the system prompt makes them refuse even when the user did not ask for a tool.
  // The switches below can still turn tools on for one chat and model without changing the global setting.
  const [toolSwitch, setToolSwitch] = useState<Record<string, { tools: boolean; web: boolean }>>({});
  const bareModel = !!models.find((m) => m.id === cur.chat.model && isUncensored(m));
  const switchKey = `${cur.chat.id}:${cur.chat.model ?? ""}`;
  // Normal models follow the one global setting (no drift). Only a bare (uncensored) chat keeps a private,
  // in-memory opt-in so turning a tool on there never touches the saved global setting or other chats.
  const switches = bareModel ? (toolSwitch[switchKey] ?? { tools: false, web: false }) : { tools: globalTools, web: globalWeb };
  const toolsOn = switches.tools;
  const webOn = switches.web;
  const [online, setOnline] = useState(true); // the engine checks the internet (PLAN 91)
  /** Read ahead (PLAN 35): on in Settings, this window is in front, and the long text in the message box. */
  const [ahead, setAhead] = useState(false);
  const [front, setFront] = useState(false);
  const [draftText, setDraftText] = useState("");
  /** The selected text of another app (PLAN 39). A new object each time, so the same text works twice. */
  const [picked, setPicked] = useState<{ text: string } | null>(null);
  const toolInfo = useRef<{ schemas: unknown[]; note: string; web_schemas: unknown[]; web_note: string } | null>(null);
  const [ask, setAsk] = useState<ToolAsk | null>(null);
  const askRef = useRef<ToolAsk | null>(null);
  const showAsk = (a: ToolAsk | null) => { askRef.current = a; setAsk(a); };
  const loadTools = () => tools.info().then((i) => { toolInfo.current = i; setGlobalTools(i.on); setGlobalWeb(i.web); }).catch(() => {});
  const maxSteps = useRef(20); // Settings > General: tool steps in one answer
  const loadPrefs = () => prefs.get().then((p) => { maxSteps.current = Number(p.tool_steps) || 20; setAskDelete(p.confirm_delete !== false); setPlace(String(p.location ?? "")); setRoles((p.roles ?? {}) as Record<string, string>); setAhead(p.read_ahead === true); setNewThink((p.new_chat_thinking ?? "off") as ThinkLevel); setImagesDir(p.paths?.images ?? ""); setMoved(p.system.stale.length > 0); return p; }).catch(() => null);
  useEffect(() => {
    loadTools();
    loadPrefs().then(async (p) => {
      // First run (PLAN 8.5): only with no chats yet; someone who already chats skips it for good.
      if (p && !p.onboarded && !quick) {
        if ((await db.listChats()).length) prefs.set("onboarded", "true").catch(() => {});
        else setOnboard(true);
      }
    });
  }, []);
  // Settings can change what a chat uses.
  useEffect(() => { if (view === "settings") return () => { loadPrefs(); }; }, [view]);
  const abortRef = useRef<AbortController | null>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  /** The view stays at the newest text until the user scrolls up; sending or going back down turns it on again. */
  const follow = useRef(true);
  const lastTop = useRef(0);
  /** The arrows: down when the user scrolled up; up too when the start is more than a screen away. */
  const [away, setAway] = useState(false);
  const [deep, setDeep] = useState(false);
  const pin = () => { const el = scrollRef.current; if (el && follow.current) el.scrollTop = el.scrollHeight; };
  const toBottom = () => { follow.current = true; setAway(false); requestAnimationFrame(pin); };
  const onScroll = () => {
    const el = scrollRef.current!;
    const below = el.scrollHeight - el.scrollTop - el.clientHeight;
    // Only a move up is the user's: new text makes `below` bigger but never moves the view.
    if (el.scrollTop < lastTop.current && below > 4) follow.current = false;
    else if (el.scrollTop >= lastTop.current && below < 40) follow.current = true;
    lastTop.current = el.scrollTop;
    setAway(!follow.current && below > 40);
    setDeep(el.scrollTop > el.clientHeight);
  };
  /** Any growth counts: text, a table, a picture that loads, or a taller message box. */
  const scroller = useCallback((el: HTMLDivElement | null) => {
    scrollRef.current = el;
    if (!el) return;
    const seen = new ResizeObserver(pin);
    seen.observe(el);
    seen.observe(el.firstElementChild!);
    return () => { seen.disconnect(); scrollRef.current = null; };
  }, []);
  const curRef = useRef(cur);
  // The ref changes at once, so code after an await never sees an old chat (a fast answer can end before React renders).
  type Cur = typeof cur;
  const setCurrent = (next: Cur | ((c: Cur) => Cur)) => {
    curRef.current = typeof next === "function" ? next(curRef.current) : next;
    setCur(curRef.current);
  };
  const busy = live !== null;

  const portSeen = () => { if (ported) localStorage.setItem("hey.portSeen", String(ported.port)); setPorted(null); };
  const show = (t: string) => { setToast(t); setTimeout(() => setToast(null), 2500); };
  const refreshChats = useCallback((q = query) => db.listChats(q).then(setChats).catch((e) => show(String(e))), [query]);

  const defaultModel = (list: ModelInfo[]) => {
    const last = localStorage.getItem("hey.lastModel");
    return (list.find((m) => m.id === last) ?? list.find((m) => m.loaded) ?? list.find((m) => m.moe && !m.error) ?? list[0])?.id ?? null;
  };

  const refreshModels = useCallback(async () => {
    const list = await listModels();
    setModels(list);
    images.models().then(setImageModels).catch(() => {});
    setCurrent((c) => (c.chat.id === 0 && !c.chat.model ? { ...c, chat: { ...c.chat, model: defaultModel(list) } } : c));
    return list;
  }, []);

  const startup = useCallback(async () => {
    setError(null);
    try {
      await connect();
      await refreshModels();
    } catch (e) {
      setError({ message: e instanceof Error ? e.message : String(e), retry: startup });
    }
  }, [refreshModels]);

  useEffect(() => { startup(); }, [startup]);
  useEffect(() => { refreshChats(query); }, [query]); // eslint-disable-line react-hooks/exhaustive-deps

  // Elapsed seconds while a model loads or waits.
  useEffect(() => {
    if (!live?.notice) return;
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, [live?.notice]);

  // Another app may switch the model through the API (PLAN 6.4). Tell the user. Only when this
  // window's last answer used the chat's model: a model the user just picked is not "switched".
  const lastUsed = useRef<string | null>(null);
  useEffect(() => {
    const check = () =>
      engineStatus()
        .then((s) => {
          setOnline(s.online !== false);
          setRam(`${s.loaded.length ? `Model uses ${gb(s.ram.models_bytes)} RAM` : "No model in RAM"} · ${gb(s.ram.free_bytes)} free`);
          setPorted(s.port_user && localStorage.getItem("hey.portSeen") !== String(s.port) ? { port: s.port, wanted: s.wanted_port, user: s.port_user } : null);
          if (busy || !cur.chat.model) return;
          const other = lastUsed.current === cur.chat.model && s.loaded.find((id) => id !== cur.chat.model);
          const name = (id: string) => models.find((m) => m.id === id)?.display_name ?? id;
          setBanner(other && !s.loaded.includes(cur.chat.model!) ? `Another app switched the model to ${name(other)}. Your next message loads ${name(cur.chat.model!)} again.` : null);
        })
        .catch(() => {});
    check();
    const t = setInterval(check, 5000);
    return () => clearInterval(t);
  }, [busy, cur.chat.model, models]);

  // Tray events and the other window: latest handlers via a ref, so the listeners subscribe once.
  const on = useRef({ newChat: () => {}, openChat: (_id: number) => {}, settings: () => {}, toast: (_t: string) => {}, selection: (_t: string) => {}, focus: () => {}, asked: () => {} });
  useEffect(() => {
    // A hidden window can say that it has the focus (Hey started in the tray), so ask if it is visible too.
    const look = () => void win.visible().then((v) => setFront(v && document.hasFocus()), () => {});
    look();
    const subs = [
      onEvent("hey://new-chat", () => on.current.newChat()),
      onEvent<number>("hey://open-chat", (id) => on.current.openChat(id)),
      onEvent("hey://settings", () => on.current.settings()),
      onEvent<string>("hey://selection", (t) => on.current.selection(t)),
      onEvent<string>("hey://toast", (t) => on.current.toast(t)),
      onEvent<string>("hey://hidden", (label) => { if (label === win.label()) { stopReading(); setFront(false); } }),
      onEvent("hey://shown", () => { if (win.label() === "quick") inputRef.current?.focus(); look(); }),
      onEvent<ToolAsk>("hey://tool-ask", (a) => { showAsk(a); on.current.asked(); }),
    ];
    // Both windows share hey.db: show what the other window changed.
    const focus = () => on.current.focus();
    window.addEventListener("focus", focus);
    window.addEventListener("focus", look);
    window.addEventListener("blur", look);
    return () => {
      window.removeEventListener("focus", look);
      window.removeEventListener("blur", look);
      window.removeEventListener("focus", focus);
      subs.forEach((p) => p?.then((off) => off()).catch(() => {}));
    };
  }, []);

  /** The first use of a big non-MoE model asks once (PLAN 14.2). */
  const guard = (id: string, then: () => void) => {
    const m = models.find((x) => x.id === id);
    if (m && slowDense({ moe: m.moe, size: m.size_bytes, tps: m.median_tps }) && !localStorage.getItem(`hey.nonMoeOk.${id}`)) setNonMoe({ m, then });
    else then();
  };

  const openChat = async (id: number) => {
    setBrief(false);
    // The open chat, also while it answers: only go back to it.
    if (id === curRef.current.chat.id) { setView("chat"); return toBottom(); }
    if (busy) return show(BUSY);
    setView("chat");
    const r = await db.getChat(id);
    if (!r) return refreshChats();
    setCurrent({ chat: r[0], msgs: r[1] });
    toBottom();
    setError(null);
    setWarnings([]);
    setBanner(null);
  };

  const newChat = () => {
    setBrief(false);
    if (busy) return;
    setView("chat");
    setCurrent({ chat: draft(defaultModel(models)), msgs: [] });
    setError(null);
    setWarnings([]);
    inputRef.current?.focus();
  };

  const patchChat = async (patch: ChatPatch) => {
    const chat = { ...curRef.current.chat, ...patch } as Chat;
    setCurrent((c) => ({ ...c, chat }));
    if (chat.id !== 0) {
      await db.updateChat(chat.id, patch);
      refreshChats();
    }
  };

  /** `ended`: the live answer goes away in the same paint as the saved one comes, so the view does not jump. */
  const reload = async (chatId: number, ended = false) => {
    let r;
    try {
      r = await db.getChat(chatId);
    } finally {
      if (ended) setLive(null);
    }
    if (r && curRef.current.chat.id === chatId) setCurrent({ chat: r[0], msgs: r[1] });
    refreshChats();
  };

  /** The request for this chat. Read ahead sends the same one, or its work would be for nothing. */
  function request(chat: Chat, history: Message[], more: boolean, loadAnyway = false) {
    const model = models.find((m) => m.id === chat.model);
    // Tools: not when continuing a cut answer (that sends no new question).
    const all = toolInfo.current;
    const webOnly = !toolsOn;
    const picked = !more && (toolsOn || webOn) && model?.capabilities.tools && all
      ? (webOnly ? { schemas: all.web_schemas, note: all.web_note } : all)
      : null;
    // No internet: no web tools. The other tools stay.
    const info = !picked || online ? picked : webOnly ? null : { schemas: picked.schemas.filter((t) => !WEB_TOOLS.includes(toolName(t))), note: `${picked.note} ${NO_NET_NOTE}` };
    // generate_image (PLAN 15.2): offered when an image model is installed and a tool switch is on.
    // With both switches off no `tools` field is sent at all: a bare request for models that over-refuse tool prompts.
    const draw = !more && (toolsOn || webOn) && imageModels.length > 0 && !!model?.capabilities.tools;
    const schemas = [...(info?.schemas ?? []), ...(draw ? [IMAGE_TOOL] : [])];
    const note = [info?.note, draw ? IMAGE_NOTE : null].filter(Boolean).join("\n\n");
    const body = buildBody(chat, history, model, loadAnyway, new Date(), !!info && online, schemas.length > 0, place, brief);
    const sent = body.messages as Record<string, unknown>[];
    if (schemas.length) {
      if (sent[0]?.role === "system") sent[0] = { ...sent[0], content: `${sent[0].content}\n\n${note}` };
      else sent.unshift({ role: "system", content: note });
      body.tools = schemas;
    }
    return { body, sent, schemas, webOnly };
  }

  // Read ahead (PLAN 35): the open chat, and a long text in the box, before Enter. The engine drops it for real work.
  const usable = models.find((m) => m.id === cur.chat.model && !m.error)?.id;
  useEffect(() => {
    if (!ahead || !front || busy || view !== "chat" || !usable || onboard) return;
    const t = setTimeout(() => {
      const next = { role: "user", content: draftText } as Message;
      modelApi.readAhead(request(withDefaultThink(cur.chat, newThink), [...cur.msgs, next], false).body).catch(() => {}); // no RAM: the real message tells the user
    }, 700);
    return () => clearTimeout(t);
  }, [ahead, front, busy, view, onboard, usable, cur.chat.id, cur.chat.thinking, cur.chat.system_prompt, cur.chat.params, cur.msgs, newThink, draftText, toolsOn, webOn, online, imageModels.length]); // eslint-disable-line react-hooks/exhaustive-deps

  async function generate(chat: Chat, history: Message[], mode: Mode, loadAnyway = false, deeper = false) {
    toBottom();
    setError(null);
    setBanner(null);
    setWarnings([]);
    // Look deeper: the same messages as a new question after the quick answer, so only the new pages are read. The quick
    // answer stays above them.
    const quickOld = deeper && mode.kind === "regen" ? mode.target : null;
    const { body, sent, schemas, webOnly } = request(chat, quickOld ? [...history, quickOld, { ...quickOld, ...DEEPER, reasoning: null, stats: null }] : history, mode.kind === "continue", loadAnyway);
    const thinkOff = (body.chat_template_kwargs as { enable_thinking?: boolean } | undefined)?.enable_thinking === false;
    const tool_thought = (thinkOff && schemas.length > 0) || undefined;
    const firstStep = quickOld ? sent.indexOf(quickOld.stats!.history![0]) : sent.length;
    const steps: string[] = [];
    // What stays above the last text, in order (PLAN 79). Look deeper goes on below the quick answer.
    const flow: Done[] = mode.kind === "continue" || quickOld ? [...flowOf((mode as { target: Message }).target)] : [];
    const step = (t: string) => { steps.push(t); flow.push({ tool: t }); };
    const offered = (name: string) => schemas.some((x) => (x as { function: { name: string } }).function.name === name);
    if (quickOld) {
      steps.push(...(quickOld.stats?.tools ?? []));
      body.tool_choice = { type: "function", function: { name: "web_fetch" } };
    }
    // A long file is cut to the parts that fit the last message (quick.rs), so ANSWER_NOW must not come after one.
    const mayQuick = webOnly && !deeper && offered("web_search") && !history.some((m) => m.role === "user" && splitAttachments(m.content).files.length);
    let quickWeb = false, told = false;
    let failedCall = "", repeated = 0;
    const pics: { links: string; meta: ReturnType<typeof pictureMeta> }[] = [];
    const picText = () => pics.map((p) => p.links).join("\n");
    let badArgs = 0;
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    const base: Message =
      mode.kind === "new"
        ? { id: -1, chat_id: chat.id, seq: 0, role: "assistant", content: "", reasoning: null, stats: null, versions: [], active: 0, created_at: Date.now() }
        : { ...mode.target, stats: null };
    const prefix = mode.kind === "continue" ? mode.target.content : "";
    let content = "";
    let reasoning = (mode.kind === "continue" || quickOld) && mode.kind !== "new" ? (mode.target.reasoning ?? "") : "";
    let thoughtFrom = quickOld ? reasoning.length : 0; // where the thought of this tool step starts in `reasoning`
    let timings: Record<string, number> | null = null;
    let usage: Record<string, number> | null = null;
    let finish: string | null = null;
    let thinkStart: number | null = null;
    let thinkMs = mode.kind === "continue" || quickOld ? ((mode as { target: Message }).target.stats?.thinking_s ?? 0) * 1000 || null : null;
    const thinkEnd = () => {
      if (thinkStart == null) return;
      thinkMs = (thinkMs ?? 0) + Date.now() - thinkStart;
      thinkStart = null;
    };
    /** A round is over: its thought and its text go into the flow. */
    const roundEnds = (text: string) => {
      const last = thoughtSoFar(flow);
      if (reasoning.length > last.end) flow.push({ thought: reasoning.length, s: Math.max(0, (thinkMs ?? 0) / 1000 - last.s) });
      if (text.trim()) flow.push({ text });
    };
    if (quickOld) roundEnds(quickOld.content);
    // Each paint reads the whole text again, and on a small PC the model needs that processor time. So: the first words
    // at once, then a gap that grows with the text (from 0.1 to 0.5 s).
    let timer = 0;
    let painted = 0;
    /** What a tool step does now. Without it nothing moves while a page loads and the model reads it. */
    let doing: string | null = null;
    /** The engine raised the context for this chat (PLAN 45). */
    let note: string | undefined;
    const liveMsg = (): Message => ({ ...base, content: [picText(), prefix + content].filter(Boolean).join("\n\n"), reasoning: reasoning || null, stats: flow.length || note || tool_thought ? { note, tool_thought, flow: [...flow], ...(thinkMs != null && { thinking_s: thinkMs / 1000 }) } : null });
    const paint = () => {
      if (timer) return;
      const gap = Math.min(500, 100 + (prefix.length + content.length + reasoning.length) / 27);
      timer = window.setTimeout(() => {
        timer = 0;
        painted = performance.now();
        setLive((l) => ({ since: l?.since ?? Date.now(), notice: doing, picture: l?.picture, msg: liveMsg() }));
      }, Math.max(0, painted + gap - performance.now()));
    };
    let failed: { message: string; loadAnyway: boolean; card?: boolean } | null = null;
    setLive({ since: Date.now(), notice: quickOld ? (doing = "Looking deeper…") : null, msg: liveMsg() });
    const warns: string[] = [];
    // Safety net (PLAN 69), once per answer: the model says it cannot search while web_search is offered. Then it must
    // search (`tool_choice`), and if its reply does not start with the search, Hey searches itself.
    const asked = history.filter((m) => m.role === "user").map((m) => splitAttachments(m.content).text);
    const netQ = offered("web_search") ? netQuery(asked.at(-2) ?? "", asked.at(-1) ?? "") : "";
    let net: boolean | null = netQ ? null : false; // null = the first sentence is not complete yet
    let mayOffer = !!netQ; // also once: "Would you like me to search?"
    let forced = false;
    try {
      for (;;) {
        const calls: ToolCall[] = [];
        for await (const ev of chatStream(body, ctrl.signal)) {
          if (ev.type === "notice") {
            const notice = ev.text === "reading your message" ? doing : ev.text; // null shows "Reading your message…"
            setLive((l) => (l ? { ...l, notice, since: l.notice ? l.since : Date.now() } : l));
            continue;
          }
          if (ev.type === "warning" && (ev.text.includes("raised the context") || ev.text.startsWith(QUICK_READ))) { note = !note || note.includes(ev.text) ? ev.text : `${note} ${ev.text}`; setLive((l) => l && { ...l, msg: { ...l.msg, stats: { ...l.msg.stats, note } } }); continue; }
          if (ev.type === "warning") { if (!ev.text.startsWith("Reloaded") && !ev.text.includes("is not a MoE") && !warns.includes(ev.text)) warns.push(ev.text); continue; } // "not MoE": Hey asked before the first use, and the model button has a sign
          if (ev.type === "progress") { setLive((l) => l && { ...l, read: slowRead(ev.p, l.read) }); continue; }
          if (forced && !calls.length && (ev.type === "reasoning" || (ev.type === "content" && ev.text.trim()))) break;
          if (ev.type !== "reasoning") thinkEnd(); // a tool step is not thinking time
          if (ev.type === "tool_call") {
            addCallDelta(calls, ev);
            // The model still writes what to draw, which takes a while on a small PC: the card comes now.
            const c = calls[ev.index];
            if (c.name === "generate_image" && offered(c.name)) setLive((l) => l && { ...l, picture: { prompt: promptSoFar(c.args), job: null } });
            continue;
          }
          if (ev.type === "reasoning" || ev.type === "content") doing = null;
          if (ev.type === "reasoning") { thinkStart ??= Date.now(); reasoning += ev.text; }
          if (ev.type === "content") content += ev.text;
          if (ev.type === "finish") finish = ev.reason;
          if (ev.type === "usage") usage = ev.usage;
          if (ev.type === "timings") timings = ev.timings;
          if (net === null && ev.type === "content" && !calls.length && (net = webDenied(content))) break;
          paint();
        }
        const denied = ((net ?? webDenied(content, true)) || (mayOffer && offersSearch(content))) && !calls.length;
        net = mayOffer = false;
        if (denied) {
          content = "";
          forced = true;
          body.tool_choice = { type: "function", function: { name: "web_search" } };
          doing = "Searching the web…";
          paint();
          continue;
        }
        if (forced && !calls.length) calls.push({ id: "", name: "web_search", args: JSON.stringify({ query: netQ }) });
        forced = false;
        delete body.tool_choice;
        if (!schemas.length || !calls.length) break;
        quickWeb = false; // the model goes on by itself
        // One round of tool calls: run each (Rust asks the user when needed), send the results back.
        sent.push(callMessage(content, calls, reasoning.slice(thoughtFrom)));
        roundEnds(content);
        content = "";
        thoughtFrom = reasoning.length;
        for (const [i, c] of calls.entries()) {
          ctrl.signal.throwIfAborted();
          if (steps.length >= maxSteps.current) throw new Error(`Stopped after ${maxSteps.current} tool steps. Ask again with a smaller task, or allow more in Settings > General.`);
          if (c.name === "generate_image") {
            const a = imageArgs(c.args);
            let text = typeof a === "string" ? a : "";
            if (text) setLive((l) => l && { ...l, picture: undefined });
            if (typeof a !== "string") {
              const job = await runPicture({ prompt: a.prompt, size: a.size, n: a.n, hey_load_anyway: loadAnyway || undefined }, ctrl.signal);
              pics.push({ links: pictureLinks(a.prompt, job.files), meta: pictureMeta(job) });
              text = `Done: ${job.files.length} picture(s) made and shown to the user (seed ${job.ask.seed}, ${job.seconds} s). Reply with one short sentence. Do not add links or images.`;
            }
            step(`generate_image: ${typeof a === "string" ? "bad arguments" : `${a.prompt} · ${took((pics.at(-1)!.meta.seconds ?? 0) * 1000)}`}`);
            if (typeof a !== "string") flow.push({ text: pics.at(-1)!.links });
            sent.push({ role: "tool", tool_call_id: c.id || `call_${i}`, content: text });
            if (typeof a === "string" && ++badArgs >= 2) throw new Error(`The model sent bad tool arguments again, so Hey stopped. Last error: ${text}`);
            continue;
          }
          // Only tools this request offered run (the image tool is offered without the switches).
          if (!offered(c.name)) {
            step(`${c.name}: not offered`);
            sent.push({ role: "tool", tool_call_id: c.id || `call_${i}`, content: `The tool ${c.name} is not available in this chat.` });
            continue;
          }
          // The same step right after it failed: small models do this again and again.
          if (failedCall === c.name + c.args) {
            if (repeated++) throw new Error("The model tried the same failed step again and again, so Hey stopped. Ask in other words, or ask for less.");
            step(`${c.name} (the same step again: not run)`);
            sent.push({ role: "tool", tool_call_id: c.id || `call_${i}`, content: AGAIN });
            continue;
          }
          doing = toolNotice(c.name, c.args);
          paint();
          const r = await tools.call(chat.id, c.name, c.args, webOnly);
          if (ctrl.signal.aborted) throw new DOMException("stopped", "AbortError");
          failedCall = isFailure(r.text) ? c.name + c.args : "";
          step(`${r.summary || c.name} · ${took(r.ms)}`); // the summary starts with the tool name
          sent.push({ role: "tool", tool_call_id: c.id || `call_${i}`, content: r.text });
          if (r.bad_args && ++badArgs >= 2) throw new Error(`The model sent bad tool arguments again, so Hey stopped. Last error: ${r.text}`);
        }
        if (mayQuick && !told && calls.length === calls.filter((c) => c.name === "web_search").length && sent.slice(-calls.length).some((m) => String(m.content).startsWith(FOUND))) {
          sent.push(...ANSWER_NOW);
          quickWeb = told = true;
        }
        doing = "Reading the result…";
        paint();
      }
    } catch (e) {
      if (!ctrl.signal.aborted) {
        const msg = e instanceof Error ? e.message : String(e);
        failed = {
          message: e instanceof TypeError ? `The Hey engine is not reachable (${msg}). Retry starts it again.` : msg,
          loadAnyway: e instanceof ApiError && e.code === "insufficient_memory",
          card: e instanceof ApiError && e.code === "card_too_small",
        };
      }
      finish = failed ? "error" : "stopped";
    }
    clearTimeout(timer);
    const nothing = !!failed && !content && !pics.length && (!!quickOld || !(reasoning && mode.kind !== "continue"));
    thinkEnd();
    setWarnings(warns);
    content = [picText(), content].filter(Boolean).join("\n\n");
    // Look deeper without a new text: the quick answer stays as it was.
    if (!content && (quickOld ? !failed : !reasoning.trim() && finish === "stopped" && !flow.some((d) => "text" in d))) {
      if (quickOld && finish !== "stopped") show("The model wrote no fuller answer. The quick answer stays.");
      setLive(null);
      return;
    }
    if (!nothing) lastUsed.current = chat.model;
    const error = failed && { message: failed.message, ram: failed.loadAnyway || undefined, card: failed.card || undefined, more: mode.kind === "continue" || undefined };
    const stats = { ...statsFrom(timings, usage, thinkMs, finish), ...(note && { note }), ...(tool_thought && reasoning && { tool_thought }), ...(quickWeb && content && { quick: true }), ...(steps.length ? { tool_steps: steps.length, tools: steps, history: shortSteps(sent.slice(firstStep)) } : {}), ...(flow.length ? { flow } : {}), ...(pics.length ? { images: pics.map((p) => p.meta) } : {}), ...(error && { error }) };
    const v = { content, reasoning: reasoning || null, stats };
    let saved: Message | null = null;
    try {
      if (mode.kind === "new") {
        saved = await db.saveMessage({ chat_id: chat.id, role: "assistant", ...v, versions: [v], active: 0 });
      } else if (nothing && error && (mode.kind === "continue" || mode.target.content)) {
        saved = await db.saveMessage({ ...mode.target, stats: { ...mode.target.stats, error } }); // the good text stays
      } else if (mode.kind === "regen") {
        const versions = [...mode.target.versions.filter((x, i) => (!x.stats?.error || x.content || x.reasoning) && !(quickOld && i === quickOld.active)), v];
        saved = await db.saveMessage({ ...mode.target, ...v, versions, active: versions.length - 1 });
      } else {
        const t = mode.target;
        const full = { content: t.content + content, reasoning: v.reasoning, stats }; // continue: no tools, so no pictures
        const versions = t.versions.length ? t.versions.map((x, i) => (i === t.active ? full : x)) : [full];
        saved = await db.saveMessage({ ...t, ...full, versions });
      }
    } catch (e) {
      show(`The answer could not be saved: ${e}`);
    }
    await reload(chat.id, true);
    // The error is saved with the message, which shows it (`retryFailed`). This card is only for when saving failed too.
    if (failed && !saved) setError({ message: failed.message, retry: () => generate(chat, history, mode), loadAnyway: failed.loadAnyway ? () => generate(chat, history, mode, true) : undefined });
    refreshModels().catch(() => {});
    inputRef.current?.focus();
  }

  /** Polls a picture job and shows its progress card. The Stop button (abort) cancels it. */
  async function runPicture(body: PictureOpts & { prompt: string; hey_load_anyway?: boolean }, signal: AbortSignal): Promise<ImageJob> {
    setLive((l) => l && { ...l, picture: { prompt: body.prompt, job: null } }); // the start can take some seconds
    const { id } = await images.start(body);
    const cancel = () => { images.cancel(id).catch(() => {}); };
    signal.addEventListener("abort", cancel);
    if (signal.aborted) cancel(); // Stop came before the job had an id
    try {
      for (;;) {
        const job = await images.job(id);
        const done = job.status === "completed" || job.status === "failed" || job.status === "cancelled";
        setLive((l) => (l ? { ...l, picture: done ? undefined : { prompt: body.prompt, job } } : l));
        if (job.status === "completed") return job;
        if (done) throw signal.aborted ? new DOMException("stopped", "AbortError") : new Error(`The picture failed: ${job.error ?? job.status}`);
        await sleep(400);
      }
    } finally {
      signal.removeEventListener("abort", cancel);
    }
  }

  /** A picture without the chat model: /image, "Make variations", "New seed", and models without tools. */
  async function makePicture(chat: Chat, prompt: string, opts: PictureOpts = {}, note = "", label = "", loadAnyway = false) {
    toBottom();
    setError(null);
    setWarnings([]);
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    const base: Message = { id: -1, chat_id: chat.id, seq: 0, role: "assistant", content: "", reasoning: null, stats: null, versions: [], active: 0, created_at: Date.now() };
    setLive({ since: Date.now(), notice: null, msg: base, picture: { prompt, job: null } });
    try {
      const job = await runPicture({ prompt, ...opts, hey_load_anyway: loadAnyway || undefined }, ctrl.signal);
      const content = [pictureLinks(prompt, job.files), note].filter(Boolean).join("\n\n");
      const stats = { images: [pictureMeta(job)], ...(label ? { picture_from: label } : {}) };
      await db.saveMessage({ chat_id: chat.id, role: "assistant", content, stats, versions: [{ content, reasoning: null, stats }], active: 0 });
    } catch (e) {
      if (!ctrl.signal.aborted) {
        const error = { message: e instanceof Error ? e.message : String(e), ram: (e instanceof ApiError && e.code === "insufficient_memory") || undefined, picture: { prompt, opts, note, label } };
        const stats = { finish: "error", error };
        await db.saveMessage({ chat_id: chat.id, role: "assistant", content: "", stats, versions: [{ content: "", reasoning: null, stats }], active: 0 })
          .catch(() => setError({ message: error.message, retry: () => makePicture(chat, prompt, opts, note, label) }));
      }
    }
    await reload(chat.id, true);
    inputRef.current?.focus();
  }

  /** A message that makes a picture without the chat model: "/image ..." always; "draw ..." when the chat model cannot call generate_image (PLAN 15.2). */
  const directPicture = (chat: Chat, text: string) => {
    const m = models.find((x) => x.id === chat.model);
    const cmd = imageCommand(text);
    return { cmd, direct: cmd ?? (imageModels.length && m && !m.capabilities.tools && wantsPicture(text) ? text : null) };
  };

  const send = async (text: string) => {
    let chat = withDefaultThink(curRef.current.chat, newThink);
    const { cmd, direct } = directPicture(chat, text);
    if (direct !== null && !imageModels.length) return show("No image model is installed. Get one on the Models page (Image models).");
    if (!chat.model && direct === null) return show("Pick a model first.");
    if (chat.id === 0) {
      chat = await db.createChat({ ...chat, title: titleFrom(cmd ?? text) });
      dropDraft(chat.id);
    }
    const user = await db.saveMessage({ chat_id: chat.id, role: "user", content: text });
    const msgs = [...curRef.current.msgs, user];
    setCurrent({ chat, msgs });
    refreshChats();
    if (direct !== null) return makePicture(chat, direct, {}, cmd ? "" : NO_TOOLS_NOTE);
    localStorage.setItem("hey.lastModel", chat.model!);
    await generate(chat, msgs, { kind: "new" });
  };

  const { msgs } = cur;
  const chat = withDefaultThink(cur.chat, newThink);
  const model = models.find((m) => m.id === chat.model);
  const role = Object.keys(roles).find((r) => roles[r] === chat.system_prompt);
  const roleNow = role && `role:${role}`;
  const before = (m: Message) => msgs.filter((x) => x.seq < m.seq);

  const regenerate = (m: Message) => {
    const q = before(m).findLast((x) => x.role === "user"); // picture answers can follow each other (variations)
    const { cmd, direct } = q?.role === "user" ? directPicture(chat, q.content) : { cmd: null, direct: null };
    // A /image answer: a new picture with a new seed, next to the old one.
    if (direct !== null) return makePicture(chat, direct, {}, cmd ? "" : NO_TOOLS_NOTE, `Again: ${direct}`);
    return generate(chat, before(m), { kind: "regen", target: m });
  };
  /** Retry on a saved error: a new version of that answer (or more of it), not a second answer. */
  const retryFailed = async (m: Message, loadAnyway = false) => {
    const { picture: p, more } = m.stats!.error!;
    if (p) {
      await db.deleteMessage(m.id);
      setCurrent((c) => ({ ...c, msgs: c.msgs.filter((x) => x.id !== m.id) }));
      return makePicture(chat, p.prompt, p.opts, p.note, p.label, loadAnyway);
    }
    return more ? generate(chat, [...before(m), m], { kind: "continue", target: m }, loadAnyway) : generate(chat, before(m), { kind: "regen", target: m }, loadAnyway);
  };
  /** The model does not fit on the graphics card: the chat keeps the choice, then the same answer is tried again. */
  const cardChoice = async (m: Message, gpu: "on" | "off") => {
    await patchChat({ params: { ...curRef.current.chat.params, gpu } });
    const c = { ...chat, params: { ...chat.params, gpu } };
    return m.stats?.error?.more ? generate(c, [...before(m), m], { kind: "continue", target: m }) : generate(c, before(m), { kind: "regen", target: m });
  };
  /** The same question again, now with the whole file. The chat keeps this: another choice later means a new read. */
  const readAll = async (m: Message) => {
    await patchChat({ params: { ...curRef.current.chat.params, read_all: true } });
    return generate({ ...chat, params: { ...chat.params, read_all: true } }, before(m), { kind: "regen", target: m });
  };
  const cont = (m: Message) => generate(chat, [...before(m), m], { kind: "continue", target: m });
  const editResend = async (m: Message, text: string) => {
    const saved = await db.saveMessage({ ...m, content: text });
    await db.deleteMessagesAfter(chat.id, m.seq);
    const history = [...before(m), saved];
    setCurrent({ chat, msgs: history });
    const { cmd, direct } = directPicture(chat, text);
    if (direct !== null) return makePicture(chat, direct, {}, cmd ? "" : NO_TOOLS_NOTE);
    await generate(chat, history, { kind: "new" });
  };
  const removeChat = async (c: Chat) => {
    await db.deleteChat(c.id);
    if (c.id === curRef.current.chat.id) setCurrent({ chat: draft(defaultModel(models)), msgs: [] });
    refreshChats();
  };
  const removeAll = async (all: Chat[]) => {
    await db.deleteChats(all.map((c) => c.id));
    const { chat } = curRef.current;
    if (chat.id && !(await db.getChat(chat.id))) setCurrent({ chat: draft(defaultModel(models)), msgs: [] });
    refreshChats();
  };
  const deleteMsg = async (m: Message) => { await db.deleteMessage(m.id); await reload(chat.id); };
  const switchVersion = async (m: Message, i: number) => {
    const v = m.versions[i];
    await db.saveMessage({ ...m, content: v.content, reasoning: v.reasoning, stats: v.stats, active: i });
    await reload(chat.id);
  };
  const stop = () => {
    abortRef.current?.abort();
    tools.stop(curRef.current.chat.id).catch(() => {});
    // A waiting tool question is answered "no", so the tool loop can end.
    if (askRef.current) { tools.answer(askRef.current.id, "no").catch(() => {}); showAsk(null); }
  };
  const answerAsk = (a: "yes" | "no" | "always") => {
    if (!askRef.current) return;
    tools.answer(askRef.current.id, a).catch(() => {});
    showAsk(null);
  };
  const setTools = (on: boolean) => {
    if (bareModel) setToolSwitch((prev) => ({ ...prev, [switchKey]: { ...(prev[switchKey] ?? { tools: false, web: false }), tools: on } }));
    else { setGlobalTools(on); tools.set(on).catch((e) => show(String(e))); }
  };
  const setWeb = (on: boolean) => {
    if (bareModel) setToolSwitch((prev) => ({ ...prev, [switchKey]: { ...(prev[switchKey] ?? { tools: false, web: false }), web: on } }));
    else { setGlobalWeb(on); tools.setWeb(on).catch((e) => show(String(e))); }
  };

  on.current = {
    newChat,
    openChat: (id) => (id ? openChat(id) : newChat()),
    settings: () => { setSettingsPage("General"); setView("settings"); },
    toast: show,
    asked: () => { if (view !== "chat") show("A tool needs your answer. Click the chat with the ? sign."); },
    selection: (t) => {
      if (busy) return show("Hey is still writing. Press the key again when it is done.");
      newChat();
      if (t) setPicked({ text: t });
      else show("No selected text was found.");
    },
    focus: () => {
      if (quick) win.hold(false).catch(() => {});
      loadTools();
      loadPrefs();
      refreshChats();
      if (!busy && curRef.current.chat.id) reload(curRef.current.chat.id).catch(() => {});
      // An empty new chat takes the model last used in either window (shared localStorage).
      else if (!busy && curRef.current.msgs.length === 0) {
        const m = defaultModel(models);
        if (m) setCurrent((c) => (c.chat.id === 0 ? { ...c, chat: { ...c.chat, model: m } } : c));
      }
    },
  };
  const togglePin = () => { const p = !pinned; setPinned(p); win.pin(p).catch(() => {}); };

  const exportAs = async (kind: "md" | "txt") => {
    const text = kind === "md" ? toMarkdown(chat, msgs, imagesDir) : toText(chat, msgs);
    try {
      const path = await saveFile(fileName(chat.title, kind), text);
      if (path) show(`Saved ${path}`);
    } catch (e) {
      show(String(e));
    }
  };
  // Shortcuts (PLAN 8.3).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const k = e.key.toLowerCase();
      if (e.ctrlKey && !e.shiftKey && k === "n") { e.preventDefault(); newChat(); }
      else if (e.ctrlKey && k === "k") { e.preventDefault(); searchRef.current?.focus(); }
      else if (e.ctrlKey && e.shiftKey && k === "c") {
        const last = [...curRef.current.msgs].reverse().find((m) => m.role === "assistant");
        if (last) { e.preventDefault(); navigator.clipboard.writeText(last.content).then(() => show("Copied the last answer.")); }
      } else if (e.ctrlKey && k === ",") { e.preventDefault(); setSettingsOpen(true); }
      else if (k === "escape" && live) stop();
      // Esc hides the quick window, unless a dialog or menu is open (Esc closes that first).
      else if (k === "escape" && quick && !e.defaultPrevented && !document.querySelector("[role=dialog],[role=menu]")) win.hide().catch(() => {});
    };
    // A native file picker takes the focus; the quick window must not hide under it.
    const onClick = (e: MouseEvent) => { if (quick && (e.target as HTMLElement).matches?.("input[type=file]")) win.hold(true).catch(() => {}); };
    window.addEventListener("keydown", onKey);
    window.addEventListener("click", onClick, true);
    return () => { window.removeEventListener("keydown", onKey); window.removeEventListener("click", onClick, true); };
  });

  const shown = live ? (live.msg.id === -1 ? [...msgs, live.msg] : msgs.map((m) => (m.id === live.msg.id ? live.msg : m))) : msgs;
  // A picture-only answer has no token count; the one before it still holds the context.
  const lastAssistant = [...shown].reverse().find((m) => m.role === "assistant" && m.stats?.ctx_used != null);
  const ctxUsed = lastAssistant?.stats?.ctx_used ?? 0;
  const secs = live ? Math.max(0, Math.round((Date.now() - live.since) / 1000)) : 0;

  return (
    <Tooltip.Provider>
      <div className="relative flex h-full">
        {(!quick || navOpen) && (
        <div className={quick ? "absolute inset-0 z-40 flex" : "contents"}>
        <Sidebar
          chats={chats}
          currentId={chat.id || null}
          query={query}
          onQuery={setQuery}
          onOpen={(id) => { setNavOpen(false); openChat(id); }}
          onNew={() => { setNavOpen(false); newChat(); }}
          onStar={async (c) => { await db.updateChat(c.id, { pinned: !c.pinned }); refreshChats(); if (c.id === chat.id) setCurrent((x) => ({ ...x, chat: { ...x.chat, pinned: !c.pinned } })); }}
          onRename={async (c, title) => { await db.updateChat(c.id, { title }); refreshChats(); if (c.id === chat.id) setCurrent((x) => ({ ...x, chat: { ...x.chat, title } })); }}
          onDelete={(c) => (askDelete ? setToDelete(c) : removeChat(c))}
          onDeleteAll={busy ? undefined : setAllToDelete}
          busy={busy}
          asking={!!ask}
          searchRef={searchRef}
          onModels={quick ? undefined : () => setView("models")}
          onSettings={quick ? undefined : () => { setSettingsPage("General"); setView("settings"); }}
          page={view}
        />
        {quick && <button aria-label="Close the chat list" className="flex-1 bg-ink/20" onClick={() => setNavOpen(false)} />}
        </div>
        )}
        {view === "settings" ? (
          <main className="flex min-w-0 flex-1 flex-col">
            <header className="flex h-12 shrink-0 items-center border-b border-line px-4"><h1 className="px-1 text-sm font-medium">Settings</h1></header>
            <SettingsPage key={settingsPage} start={settingsPage} models={models} toast={show} />
          </main>
        ) : view === "models" ? (
          <main className="flex min-w-0 flex-1 flex-col">
            <header className="flex h-12 shrink-0 items-center border-b border-line px-4"><h1 className="px-1 text-sm font-medium">Models</h1></header>
            <ModelsPage
              models={models}
              onChanged={refreshModels}
              guard={guard}
              toast={show}
              notice={(t) => friendly(noticeText(t, models, 0).replace(/ · 0 s$| 0 s$/, ""), models)}
              onChat={(id) => { if (busy) return show(BUSY); localStorage.setItem("hey.lastModel", id); setCurrent({ chat: draft(id), msgs: [] }); setView("chat"); }}
            />
          </main>
        ) : (
        <main className="flex min-w-0 flex-1 flex-col">
          <header className={`flex h-12 shrink-0 items-center gap-1 border-b border-line ${quick ? "px-2" : "px-4"}`}>
            {quick && <IconButton label="Chats" onClick={() => setNavOpen(true)}><Menu size={16} /></IconButton>}
            <h1 className="truncate px-1 text-sm font-medium">{chat.title}</h1>
            <span className="ml-auto" />
            {quick && (
              <>
                <IconButton label="New chat (Ctrl+N)" disabled={busy} onClick={newChat}><SquarePen size={16} /></IconButton>
                <IconButton label="Open in full window" disabled={busy} onClick={() => win.openFull(chat.id)}><Maximize2 size={16} /></IconButton>
                <IconButton label={pinned ? "Unpin: hide when I click elsewhere" : "Pin: stay open when I click elsewhere"} active={pinned} onClick={togglePin}>
                  <Pin size={16} />
                </IconButton>
              </>
            )}
            {chat.id !== 0 && (
              <DropdownMenu.Root>
                <DropdownMenu.Trigger asChild>
                  <Button variant="ghost" aria-label="Chat actions"><MoreHorizontal size={16} /></Button>
                </DropdownMenu.Trigger>
                <DropdownMenu.Portal>
                  <DropdownMenu.Content align="end" sideOffset={4} className={cn(menuCls, "w-52")}>
                    <DropdownMenu.Item className={itemCls} onSelect={() => exportAs("md")}><Download size={14} /> Export as Markdown</DropdownMenu.Item>
                    <DropdownMenu.Item className={itemCls} onSelect={() => exportAs("txt")}><Download size={14} /> Export as text</DropdownMenu.Item>
                    <DropdownMenu.Item className={itemCls} onSelect={() => navigator.clipboard.writeText(toMarkdown(chat, msgs, imagesDir)).then(() => show("Copied the whole chat."))}>
                      <Copy size={14} /> Copy whole chat
                    </DropdownMenu.Item>
                  </DropdownMenu.Content>
                </DropdownMenu.Portal>
              </DropdownMenu.Root>
            )}
          </header>

          {moved && !quick && (
            <div role="status" className="flex items-center gap-2 border-b border-line bg-warn-soft px-4 py-2 text-sm text-warn">
              <Info size={15} /> <span className="flex-1">The Hey folder moved. PATH or start at login still points at the old folder.</span>
              <Button onClick={() => prefs.systemFix().then(loadPrefs).catch((e) => show(String(e)))}>Fix it</Button>
              <IconButton label="Hide" className="size-6 text-warn" onClick={() => setMoved(false)}><X size={14} /></IconButton>
            </div>
          )}
          {ported && !quick && (
            <div role="status" className="flex items-center gap-2 border-b border-line bg-warn-soft px-4 py-2 text-sm text-warn">
              <Info size={15} className="shrink-0" />
              <span className="min-w-0 flex-1">Port {ported.wanted} is used by {ported.user}, so Hey uses port {ported.port} now. Chats work as normal. If other apps use Hey, give them the new address: http://127.0.0.1:{ported.port}/v1</span>
              <Button onClick={() => prefs.set("api_port", String(ported.port)).then(() => { portSeen(); show(`Hey always uses port ${ported.port} now`); }, (e) => show(String(e)))}>Always use {ported.port}</Button>
              <IconButton label="Hide" className="size-6 text-warn" onClick={portSeen}><X size={14} /></IconButton>
            </div>
          )}
          {banner && (
            <div role="status" className="flex items-center gap-2 border-b border-line bg-warn-soft px-4 py-2 text-sm text-warn">
              <Info size={15} /> {banner}
              <IconButton label="Hide" className="ml-auto size-6 text-warn" onClick={() => setBanner(null)}><X size={14} /></IconButton>
            </div>
          )}

          <div ref={scroller} onScroll={onScroll} data-testid="scroller" className="flex-1 overflow-y-auto">
            <div className={`mx-auto flex max-w-[760px] flex-col gap-6 ${quick ? "px-4 py-4" : "px-6 py-8"}`}>
              {shown.length === 0 && !error && (
                <div className={`${quick ? "mt-6" : "mt-16"} text-center`}>
                  <p className="text-2xl font-semibold">What can I help with?</p>
                  <p className="mt-2 text-sm text-muted">{model ? `${model.display_name} runs on this PC. Nothing leaves it.` : "Hey runs AI models on this PC."}</p>
                  {!quick && <select aria-label="Role" value={roleNow ?? (chat.system_prompt ? "own:" : "")} onChange={(e) => (e.target.value === "new:" ? setSettingsOpen(true) : patchChat({ system_prompt: roles[e.target.value.slice(5)] ?? null }))} className={cn(fieldCls, "mt-4 max-w-64")}>
                    <option value="">No role</option>
                    {chat.system_prompt && !roleNow && <option value="own:">Own instructions</option>}
                    {Object.keys(roles).map((r) => <option key={r} value={`role:${r}`}>{r}</option>)}
                    <option value="new:">Make a role…</option>
                  </select>}
                  <div className={`mt-8 grid gap-3 text-left ${quick ? "grid-cols-1" : "grid-cols-2"}`}>
                    {(quick ? [EXAMPLES[0], EXAMPLES[3]] : EXAMPLES).map((ex) => (
                      <button key={ex} disabled={!model} onClick={() => send(ex)} className="rounded-xl border border-line truncate p-3 text-sm hover:bg-panel disabled:opacity-50">
                        {ex}
                      </button>
                    ))}
                  </div>
                </div>
              )}
              {shown.map((m, i) => (
                <Fragment key={m.id}>
                <MessageItem
                  msg={m}
                  streaming={live?.msg.id === m.id}
                  isLast={i === shown.length - 1}
                  busy={busy}
                  onRegenerate={() => regenerate(m)}
                  onSwitch={(v) => switchVersion(m, v)}
                  onEdit={(t) => editResend(m, t)}
                  onDelete={() => (askDelete ? setMsgToDelete(m) : deleteMsg(m))}
                  onContinue={() => cont(m)}
                  onReadAll={() => readAll(m)}
                  onDeeper={(webOn || toolsOn) && online && model?.capabilities.tools ? () => generate(chat, before(m), { kind: "regen", target: m }, false, true) : undefined}
                  onPicture={(prompt, opts) => makePicture(chat, prompt, opts, "", `${opts.n === 2 ? "Variations of" : "New seed"}: ${prompt}`)}
                />
                {m.stats?.error && live?.msg.id !== m.id && (i === shown.length - 1 || !m.content) && (
                  <ErrorBox
                    message={friendly(m.stats.error.message, models)}
                    retry={i === shown.length - 1 && !busy ? () => retryFailed(m) : undefined}
                    loadAnyway={i === shown.length - 1 && !busy && m.stats.error.ram ? () => retryFailed(m, true) : undefined}
                    card={i === shown.length - 1 && !busy && m.stats.error.card ? (gpu) => cardChoice(m, gpu) : undefined}
                  />
                )}
                </Fragment>
              ))}
              {live?.picture && <LivePicture prompt={live.picture.prompt} job={live.picture.job} onCancel={stop} />}
              {live?.notice && !ask && (
                <p role="status" className="flex items-center gap-2 text-sm text-muted">
                  <Loader2 size={15} className="shrink-0 animate-spin" /> <span className="min-w-0 truncate">{noticeText(live.notice, models, secs)}</span>
                </p>
              )}
              {live?.read?.show && !ask && (
                <p role="note" className="flex items-start gap-2 rounded-lg border border-info/25 bg-info-soft px-3 py-2 text-sm"><Info size={15} className="mt-0.5 shrink-0 text-info" />
                  <span>The model must read about {live.read.tokens.toLocaleString("en-US")} tokens first (the tool rules, this chat and your message). This is slow now, but the next messages in this chat are much faster. <b className="font-medium">{timeLeft(live.read.end && live.read.end - Date.now())}</b></span></p>
              )}
              {live && !live.notice && !live.picture && !live.msg.content && !live.msg.reasoning && !live.msg.stats?.flow?.length && !ask && (
                <p role="status" className="flex items-center gap-2 text-sm text-muted"><Loader2 size={15} className="animate-spin" /> Reading your message…</p>
              )}
              {warnings.map((w) => (
                <p key={w} className="flex items-start gap-2 rounded-lg bg-warn-soft px-3 py-2 text-sm text-warn"><Info size={15} className="mt-0.5 shrink-0" /> {friendly(w, models)}</p>
              ))}
              {error && <ErrorBox {...error} message={friendly(error.message, models)} />}
            </div>
          </div>

          <div className={`relative mx-auto w-full max-w-[760px] ${quick ? "px-3 pb-3" : "px-6 pb-5"}`}>
            {away && (
              <div className="absolute -top-11 left-1/2 flex -translate-x-1/2 gap-1.5">
                {deep && <IconButton label="Go to the start of the chat" onClick={() => { scrollRef.current!.scrollTop = 0; }} className="rounded-full border border-line bg-bg shadow-soft"><ArrowUp size={16} /></IconButton>}
                <IconButton label="Go to the newest text" onClick={toBottom} className="rounded-full border border-line bg-bg shadow-soft"><ArrowDown size={16} /></IconButton>
              </div>
            )}
            {ask && (
              <div role="alertdialog" aria-label="Tool question" className="mb-2 rounded-xl border border-warn/40 bg-warn-soft p-3 text-sm">
                <pre className="max-h-48 overflow-auto font-mono text-xs whitespace-pre-wrap">{ask.text}</pre>
                <div className="mt-2 flex flex-wrap items-center gap-2">
                  <span className="font-medium">{ask.question}</span>
                  <Button variant="primary" onClick={() => answerAsk("yes")}>{ask.question === "Allow?" ? "Allow" : "Run"}</Button>
                  <Button onClick={() => answerAsk("no")}>No</Button>
                  {ask.always && <Button onClick={() => answerAsk("always")}>Always ({ask.always})</Button>}
                </div>
              </div>
            )}
            <Composer
              chatId={chat.id}
              compact={quick}
              toolsOn={toolsOn}
              onTools={setTools}
              webOn={webOn}
              online={online}
              onWeb={setWeb}
              briefOn={brief}
              onBrief={setBrief}
              busy={busy}
              models={models}
              model={model}
              think={model ? thinkLevel(chat, model.capabilities.thinking) : null}
              ctxUsed={ctxUsed}
              onSend={send}
              onStop={stop}
              onModel={(id) => guard(id, () => { localStorage.setItem("hey.lastModel", id); patchChat({ model: id }); })}
              onThink={(l) => patchChat(l === "off" ? { thinking: false } : { thinking: true, params: { ...chat.params, reasoning_effort: l } })}
              onSettings={() => setSettingsOpen(true)}
              onSetup={(page) => {
                if (quick) return show(`Open the main window: Settings > ${page}.`);
                setSettingsPage(page);
                setView("settings");
              }}
              onDraft={setDraftText}
              picked={picked}
              inputRef={inputRef}
            />
            {!quick && ram && <p className="mt-2 text-center text-xs text-muted tabular-nums" data-testid="ram">{ram}</p>}
          </div>
        </main>
        )}
      </div>

      <ChatSettings
        chat={chat}
        roles={roles}
        onRole={(name, text) => prefs.set(`role.${name}`, text ?? "none").then(() => { loadPrefs(); show(text ? `The role "${name}" is saved.` : `The role "${name}" is deleted.`); }, (e) => show(String(e)))}
        started={msgs.length > 0}
        open={settingsOpen}
        onOpenChange={setSettingsOpen}
        onSave={(system_prompt: string | null, params: Params) => patchChat({ system_prompt, params })}
      />
      {onboard && <Onboarding models={models} refreshModels={refreshModels} onDone={() => { setOnboard(false); loadPrefs(); }} />}
      <Confirm
        open={!!toDelete}
        onOpenChange={(o) => !o && setToDelete(null)}
        title="Delete this chat?"
        text={`"${toDelete?.title}" and all its messages are deleted. You cannot undo this.`}
        action="Delete"
        onConfirm={() => removeChat(toDelete!)}
      />
      <Confirm
        open={allToDelete.length > 0}
        onOpenChange={(o) => !o && setAllToDelete([])}
        title={allToDelete.length === 1 ? "Delete 1 chat?" : `Delete ${allToDelete.length} chats?`}
        text="All chats without a star and their messages are deleted. Starred chats stay. You cannot undo this."
        action="Delete all"
        onConfirm={() => removeAll(allToDelete).catch((e) => show(String(e)))}
      />
      <Confirm
        open={!!msgToDelete}
        onOpenChange={(o) => !o && setMsgToDelete(null)}
        title={msgToDelete?.role === "user" ? "Delete your message?" : "Delete this answer?"}
        text="Only this one message is deleted. You cannot undo this. The next answer can take longer, because the model must read the changed chat again."
        action="Delete"
        onConfirm={() => deleteMsg(msgToDelete!)}
      />
      <Confirm
        open={!!nonMoe}
        onOpenChange={(o) => !o && setNonMoe(null)}
        title={`${nonMoe?.m.display_name} is not MoE`}
        text="This model is not MoE and its file is big, so it can be slow without a graphics card. Hey asks this only once for this model."
        action="Use it anyway"
        onConfirm={() => { localStorage.setItem(`hey.nonMoeOk.${nonMoe!.m.id}`, "1"); nonMoe!.then(); }}
      />
      {toast && <div role="status" className="fixed bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-lg bg-ink px-4 py-2 text-sm text-white shadow-soft">{friendly(toast, models)}</div>}
    </Tooltip.Provider>
  );
}
