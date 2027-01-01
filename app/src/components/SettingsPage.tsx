import { useEffect, useState, type ReactNode } from "react";
import { ApiError, engineStatus, FORMULA_FILES, formulasReady, searchReady, images, models as modelApi, prefs, voice, type ChatBackup, type ImageModel, type Prefs, type VoiceInfo } from "../lib/api";
import { VOICE_MODELS, VOICE_REPO } from "../lib/voice";
import type { Download } from "../lib/types";
import type { ModelInfo } from "../lib/types";
import { Button, Confirm, fieldCls, gb, Switch } from "./ui";
import { CopyButton } from "./Markdown";
import { AppUpdate } from "./AppUpdate";
import { RestoreBackup, when } from "./RestoreBackup";
import { EngineBuilds } from "./EngineBuilds";
import { EngineCompare } from "./EngineCompare";
import { cn } from "../lib/cn";
import { SAMPLERS } from "../lib/params";

const PAGES = ["General", "Models", "Downloads", "Images", "Voice", "Tools", "API", "CLI", "Engine", "About"] as const;
type Page = (typeof PAGES)[number];
const TOOLS = ["run_shell", "read_file", "write_file", "edit_file", "list_dir", "find_files", "search_text", "make_dir", "move_path", "delete_path", "get_system_info", "web_search", "web_fetch"];

export function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    // Controls that do not fit next to at least 12rem of text go below it.
    <div className="flex flex-wrap items-start gap-x-6 gap-y-2 border-b border-line py-3 last:border-0">
      <div className="min-w-48 flex-1">
        <p className="text-sm font-medium">{label}</p>
        {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
      </div>
      <div className="ml-auto flex max-w-full flex-wrap items-center justify-end gap-2">{children}</div>
    </div>
  );
}

/** A text box that saves on Enter or when it loses focus, only if the text changed. */
function Field({ label, value, onSave, placeholder, width = "w-48", secret }: { label: string; value: string; onSave: (v: string) => void; placeholder?: string; width?: string; secret?: boolean }) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  const save = () => v !== value && onSave(v);
  return (
    <input aria-label={label} value={v} placeholder={placeholder} type={secret ? "password" : "text"} onChange={(e) => setV(e.target.value)} onBlur={save}
      onKeyDown={(e) => e.key === "Enter" && save()} className={cn(fieldCls, width)} />
  );
}

export function SettingsPage({ models, toast, start = "General" }: { models: ModelInfo[]; toast: (t: string) => void; start?: Page }) {
  const [p, setP] = useState<Prefs | null>(null);
  const [page, setPage] = useState<Page>(start);
  const [restart, setRestart] = useState<string[]>([]);
  const [restarting, setRestarting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [imgModels, setImgModels] = useState<ImageModel[]>([]);
  const [vinfo, setVinfo] = useState<VoiceInfo | null>(null);
  const [vsizes, setVsizes] = useState<Record<string, number>>({});
  const [cleaning, setCleaning] = useState(false);
  const [texts, setTexts] = useState<{ bytes: number; ask?: boolean; busy?: boolean } | null>(null);
  useEffect(() => { if (page === "About") modelApi.readTexts().then((bytes) => setTexts({ bytes }), () => {}); }, [page]);
  const [eng, setEng] = useState<Awaited<ReturnType<typeof engineStatus>> | null>(null);
  const gpu = eng?.gpu ?? null;
  const card = eng?.card ?? null; // the PC's dedicated card, also when chats do not use it
  useEffect(() => { if (page === "Engine" || page === "API") engineStatus().then(setEng, () => {}); }, [page, restart]);
  /** A saved key to remove, after the question. */
  const [removing, setRemoving] = useState<{ name: string; text: string; run: () => void } | null>(null);
  const [wipe, setWipe] = useState(false);
  const [vdl, setVdl] = useState<Download[]>([]);
  const load = () => {
    voice.info().then(setVinfo, () => {});
    return prefs.get().then(setP).catch((e) => setErr(String(e)));
  };
  useEffect(() => { load(); images.models().then(setImgModels).catch(() => {}); }, []);
  // About page: the chat backups. Asked again after a change, so a new folder gets its first backup at once.
  const [restoring, setRestoring] = useState(false);
  const [backup, setBackup] = useState<ChatBackup | null>(null);
  const loaded = !!p;
  useEffect(() => {
    if (page !== "About" || !loaded) return;
    let live = true;
    setBackup(null);
    prefs.backup().then((x) => live && setBackup(x), (e) => live && setErr(String(e)));
    return () => { live = false; };
  }, [page, loaded, p?.chat_backup, p?.backup_dir]);
  // Voice page: live sizes from Hugging Face, and download progress while one runs.
  useEffect(() => {
    if (page !== "Voice") return;
    for (const m of VOICE_MODELS)
      modelApi.peek({ repo: VOICE_REPO, file: m.file, kind: "voice" }).then((r) => r.size && setVsizes((x) => ({ ...x, [m.file]: r.size! })), () => {});
    let was = 0;
    const poll = () => modelApi.downloads().then((all) => {
      const mine = all.filter((d) => d.id.startsWith("voice-models/") && d.state !== "canceled");
      const running = mine.filter((d) => d.state === "running").length;
      if (running < was) voice.info().then(setVinfo, () => {});
      was = running;
      setVdl(mine);
    }, () => {});
    poll();
    const t = setInterval(poll, 1000);
    return () => clearInterval(t);
  }, [page]);
  // Images page: the formula reader is three files, shown as one download.
  const [formulas, setFormulas] = useState<{ ready: boolean; jobs: Download[] } | null>(null);
  useEffect(() => {
    if (page !== "Images") return;
    const poll = () => Promise.all([formulasReady(), modelApi.downloads()]).then(([ready, all]) => setFormulas({ ready, jobs: all.filter((d) => d.id.startsWith("formula-models/") && d.state !== "canceled") }), () => {});
    poll();
    const t = setInterval(poll, 1000);
    return () => clearInterval(t);
  }, [page]);
  // Models page: search by meaning, one file.
  const [search, setSearch] = useState<{ ready: boolean; job?: Download } | null>(null);
  useEffect(() => {
    if (page !== "Models") return;
    const poll = () => Promise.all([searchReady(), modelApi.downloads()]).then(([ready, all]) => setSearch({ ready, job: all.find((d) => d.id.startsWith("search-model/") && d.state !== "canceled") }), () => {});
    poll();
    const t = setInterval(poll, 1000);
    return () => clearInterval(t);
  }, [page]);
  const sbad = search?.job && !["running", "verifying", "done"].includes(search.job.state) ? search.job : null;
  const fjobs = formulas?.jobs ?? [];
  const fbad = fjobs.find((d) => !["running", "verifying", "done"].includes(d.state));
  const getFormulas = async () => {
    setErr(null);
    for (const file of FORMULA_FILES)
      await modelApi.download({ file, kind: "formula" }).catch((e) => { if (!(e instanceof ApiError && e.code === "already_installed")) setErr(e instanceof Error ? e.message : String(e)); });
  };
  const set = async (key: string, value: string | number | boolean | null) => {
    setErr(null);
    try {
      const r = await prefs.set(key, value === null ? "none" : String(value));
      if (r.length) setRestart((x) => [...new Set([...x, ...r])]);
    } catch (e) {
      setErr(String(e));
    }
    await load();
  };
  const sys = async (what: "path" | "login" | "background", on: boolean) => {
    setErr(null);
    try {
      const system = await prefs.system(what, on);
      setP((x) => x && { ...x, system });
    } catch (e) {
      setErr(String(e));
    }
  };
  if (!p) return <p className="p-6 text-sm text-muted">{err ?? "Loading settings…"}</p>;
  const b = (k: string) => p[k] === true;
  const t = (k: string) => (typeof p[k] === "string" || typeof p[k] === "number" ? String(p[k]) : "");
  const moved = (s: string) => s === "moved" && <span className="text-xs text-warn">Points to an old Hey folder. Turn it off and on to fix.</span>;
  const params = (p.params ?? {}) as Record<string, number>;
  const port = eng?.port ?? Number(p.api_port); // the real one: another app may have api_port
  const key = typeof p.api_key === "string" ? p.api_key : "";
  const auth = key ? ` -H "Authorization: Bearer ${key}"` : "";
  const base = `http://127.0.0.1:${port}/v1`;
  const exModel = t("api_default_model") || models[0]?.id || "granite";
  const examples: [string, string][] = [
    ["curl", `curl ${base}/chat/completions${auth} -H "Content-Type: application/json" -d "{\\"messages\\":[{\\"role\\":\\"user\\",\\"content\\":\\"Hi\\"}]}"`],
    ["Python", `from openai import OpenAI\nclient = OpenAI(base_url="${base}", api_key="${key || "none"}")\nr = client.chat.completions.create(model="${exModel}", messages=[{"role": "user", "content": "Hi"}])\nprint(r.choices[0].message.content)`],
    ["JavaScript", `const r = await fetch("${base}/chat/completions", {\n  method: "POST",\n  headers: { "Content-Type": "application/json"${key ? `, Authorization: "Bearer ${key}"` : ""} },\n  body: JSON.stringify({ model: "${exModel}", messages: [{ role: "user", content: "Hi" }] }),\n});\nconsole.log((await r.json()).choices[0].message.content);`],
  ];
  const modelSelect = (k: string, label: string) => (
    <select aria-label={label} value={t(k)} onChange={(e) => set(k, e.target.value || null)} className={cn(fieldCls, "max-w-56")}>
      <option value="">Last used / first model</option>
      {models.map((m) => <option key={m.id} value={m.id}>{m.display_name}</option>)}
    </select>
  );

  return (
    <div className="flex min-h-0 flex-1">
      <nav aria-label="Settings pages" className="w-40 shrink-0 border-r border-line p-2">
        {PAGES.map((x) => (
          <button key={x} aria-current={page === x ? "page" : undefined} onClick={() => setPage(x)}
            className={cn("flex h-8 w-full items-center rounded-lg px-2 text-sm text-muted hover:bg-hover hover:text-ink", page === x && "bg-hover font-medium text-ink")}>
            {x}
          </button>
        ))}
      </nav>
      <section aria-label={`${page} settings`} className="min-w-0 flex-1 overflow-y-auto px-6 py-4">
        {err && <p role="alert" className="mb-3 rounded-lg border border-danger/40 px-3 py-2 text-sm text-danger">{err}</p>}
        {restart.length > 0 && (
          <div role="status" className="mb-3 flex items-center gap-3 rounded-lg border border-warn/40 bg-warn-soft px-3 py-2 text-sm">
            <span className="flex-1">The engine uses the new {restart.join(", ")} after a restart. A loaded model unloads.</span>
            <Button disabled={restarting} onClick={async () => { setErr(null); setRestarting(true); try { await prefs.restartEngine(); setRestart([]); toast("The engine is restarted."); } catch (e) { setErr(String(e)); } finally { setRestarting(false); } }}>{restarting ? "Restarting…" : "Restart engine"}</Button>
          </div>
        )}
        {page === "General" && (
          <>
            <Row label="Start Hey at login" hint="Hey starts in the tray when you log in to Windows.">{moved(p.system.login)}<Switch label="Start Hey at login" on={p.system.login !== "off"} onChange={(on) => sys("login", on)} /></Row>
            <Row label="Start minimized to the tray" hint="Hey opens no window when it starts. Click its icon near the clock to open it."><Switch label="Start minimized to the tray" on={b("start_in_tray")} onChange={(on) => set("start_in_tray", on)} /></Row>
            <Row label="Close button hides to the tray" hint="Off: the close button quits Hey."><Switch label="Close button hides to the tray" on={b("close_to_tray")} onChange={(on) => set("close_to_tray", on)} /></Row>
            <Row label="Global hotkey" hint="Opens the quick window from any app, for example Alt+Space. Empty = off. Used after Hey restarts."><Field label="Global hotkey" value={t("global_hotkey")} placeholder="off" onSave={(v) => set("global_hotkey", v || null)} /></Row>
            <Row label="Selected text hotkey" hint="Select text in any app and press this key: a menu shows what Hey can do with it, for example improve, summarize or translate. Empty = off. Used after Hey restarts."><Field label="Selected text hotkey" value={t("selection_hotkey")} placeholder="off" onSave={(v) => set("selection_hotkey", v || null)} /></Row>
            <Row label="Your location" hint="The model uses it for local news, weather and prices. It stays on this PC, but a web search can contain it. After a change, each old chat is read again once. Empty = not used."><Field label="Your location" value={t("location")} placeholder="Karachi, Pakistan" onSave={(v) => set("location", v || null)} /></Row>
            <Row label="Ask before deleting a chat or message"><Switch label="Ask before deleting a chat or message" on={b("confirm_delete")} onChange={(on) => set("confirm_delete", on)} /></Row>
          </>
        )}
        {page === "Models" && (
          <>
            <Row label="Models folder" hint={t("models_dir") || "The models folder next to Hey.exe"}>
              <Button onClick={async () => { const f = await prefs.pickFolder(); if (f) set("models_dir", f); }}>Change…</Button>
              {t("models_dir") && <Button onClick={() => set("models_dir", null)}>Default</Button>}
            </Row>
            <Row label="Models of other apps" hint="Also lists the models that LM Studio, Ollama and the Hugging Face folder have on this PC, so you do not download them again. Hey only reads these files."><Switch label="Models of other apps" on={b("other_apps_models")} onChange={(on) => set("other_apps_models", on)} /></Row>
            <Row label="One more models folder" hint={t("more_models_dir") || "For example a moved LM Studio folder. Hey only reads it."}>
              <Button onClick={async () => { const f = await prefs.pickFolder(); if (f) set("more_models_dir", f); }}>Choose…</Button>
              {t("more_models_dir") && <Button onClick={() => set("more_models_dir", null)}>None</Button>}
            </Row>
            <Row label="Default model for the CLI">{modelSelect("cli_default_model", "Default model for the CLI")}</Row>
            <Row label="Default model for the API" hint="Used when a request names no model.">{modelSelect("api_default_model", "Default model for the API")}</Row>
            <Row label="Thinking in new chats" hint="For models that can think; others ignore it. Longer is better for hard questions, but slower. You can change it in each chat with Think. A model that always thinks uses Medium when this is Off.">
              <select aria-label="Thinking in new chats" value={t("new_chat_thinking") || "off"} onChange={(e) => set("new_chat_thinking", e.target.value)} className={fieldCls}>
                {["Off", "Low", "Medium", "High"].map((x) => <option key={x} value={x.toLowerCase()}>{x}</option>)}
              </select>
            </Row>
            <h3 className="mt-6 mb-1 text-sm font-semibold">Loading and memory</h3>
            <Row label="Keep the model loaded while Hey runs" hint="The model you used last stays in RAM, also when Hey is hidden in the tray. It unloads when you quit Hey, unload it yourself, or use another model."><Switch label="Keep the model loaded while Hey runs" on={p.idle_unload_minutes === 0} onChange={(on) => set("idle_unload_minutes", on ? "never" : "5")} /></Row>
            {p.idle_unload_minutes !== 0 && <Row label="Unload the model after" hint="Minutes without use (1–120), when no Hey window is open. Frees the RAM."><Field label="Unload after minutes" width="w-24" value={t("idle_unload_minutes")} onSave={(v) => set("idle_unload_minutes", v)} /></Row>}
            <Row label="Default context" hint="Tokens a model can see (512 and up). A small number saves RAM. When a chat or an app needs more, Hey raises it until the model unloads. Each model can have its own on the Models page."><Field label="Default context" width="w-24" value={t("default_ctx")} onSave={(v) => set("default_ctx", v)} /></Row>
            <Row label="Two models at once" hint="Keeps 2 small models loaded, for example one for the CLI and one for chats. The RAM check counts both."><Switch label="Two models at once" on={p.models_max === 2} onChange={(on) => set("models_max", on ? 2 : 1)} /></Row>
            <Row label="Load even when the RAM check fails" hint="Windows may then use the page file and get very slow."><Switch label="Load anyway" on={b("load_anyway")} onChange={(on) => set("load_anyway", on)} /></Row>
            <h3 className="mt-6 mb-1 text-sm font-semibold">Reading long texts</h3>
            <Row label="Load model early" hint="When you open the Hey window, the model loads at once, before you type. Hey also reads the open chat and long texts you paste. Answers start sooner, but Hey uses the RAM and the processor earlier."><Switch label="Load model early" on={b("read_ahead")} onChange={(on) => set("read_ahead", on)} /></Row>
            <Row label="Quick read of long texts" hint="The model gets only the parts of a long file, or of a long pasted text with a question, that fit your question. So the answer starts in seconds, not minutes. An info line shows it, with a button to read everything. Not used with a graphics card, because that reads fast."><Switch label="Quick read of long texts" on={b("quick_read")} onChange={(on) => set("quick_read", on)} /></Row>
            <Row label="Search by meaning" hint="An extra for Quick read: Hey also finds parts that say it in other words, and often parts in another language, for example with an Urdu question about an English book. The first question about a long file can take 10 to 60 seconds more. Works on this PC, for files up to about 100 pages. Download: 115 MB.">
              {search?.ready ? <span className="text-sm text-muted">Installed</span>
                : search?.job?.state === "running" || search?.job?.state === "verifying" ? <span role="status" className="text-sm text-muted tabular-nums">{Math.min(99, Math.round(search.job.done / 1.15e6))}%</span>
                : <>{sbad && <span className="text-sm text-danger">{sbad.error ?? "The download stopped."}</span>}<Button disabled={!search} onClick={() => { setErr(null); modelApi.download({ kind: "search" }).catch((e) => setErr(e instanceof Error ? e.message : String(e))); }}>{sbad ? "Try again" : "Download"}</Button></>}
            </Row>
            <Row label="Keep read texts on disk" hint="For apps that send long texts, like AgentDesk. The model reads a text once; later, also after a restart, it is ready in seconds. Up to about 8 GB on disk, deleted after 30 days without use. Texts of your chats (deleted ones too) and other apps are in these files, without a password. Off deletes them all."><Switch label="Keep read texts on disk" on={b("prompt_disk")} onChange={(on) => set("prompt_disk", on)} /></Row>
            <h3 className="mt-6 mb-1 text-sm font-semibold">Sampler values for all models</h3>
            <p className="mb-2 text-xs text-muted">Empty = the model's own value. A model's values (Models page) and a chat's values come first.</p>
            {SAMPLERS.map(({ key: k, label, min, max, hint }) => (
              <Row key={k} label={label} hint={`${hint} ${min} to ${max}.`}><Field label={label} width="w-24" placeholder="model" value={params[k] === undefined ? "" : String(params[k])} onSave={(v) => set(`param.${k}`, v || null)} /></Row>
            ))}
          </>
        )}
        {page === "Tools" && (
          <>
            <Row label="Web search without tools" hint="web_search and web_fetch work without -x and with the wrench off (CLI and app)."><Switch label="Web search without tools" on={b("web_tools")} onChange={(on) => set("web_tools", on)} /></Row>
            <Row label="Tool steps in one answer" hint="5 to 100. Hey stops an answer after this many tool steps, so a model cannot loop without end."><Field label="Tool steps in one answer" width="w-24" value={t("tool_steps")} onSave={(v) => set("tool_steps", v)} /></Row>
            <Row label="Longest time for one tool (minutes)" hint="1 to 60. Hey stops a tool that runs longer and tells the model. The Stop button stops a tool at any time."><Field label="Longest time for one tool (minutes)" width="w-24" value={t("tool_minutes")} onSave={(v) => set("tool_minutes", v)} /></Row>
            <Row label="Exa API key" hint={p.exa_api_key ? "Set. web_search tries Exa first." : "Optional. Without keys, web_search uses DuckDuckGo."}><Field label="Exa API key" secret placeholder={p.exa_api_key ? "••••••" : "none"} value="" onSave={(v) => v && set("exa_api_key", v)} />{b("exa_api_key") && <Button onClick={() => setRemoving({ name: "Exa API key", text: "Web search then works without Exa.", run: () => set("exa_api_key", null) })}>Remove</Button>}</Row>
            <Row label="Tavily API key" hint={p.tavily_api_key ? "Set. Used when Exa has no key or fails." : "Optional."}><Field label="Tavily API key" secret placeholder={p.tavily_api_key ? "••••••" : "none"} value="" onSave={(v) => v && set("tavily_api_key", v)} />{b("tavily_api_key") && <Button onClick={() => setRemoving({ name: "Tavily API key", text: "Web search then works without Tavily.", run: () => set("tavily_api_key", null) })}>Remove</Button>}</Row>
            <h3 className="mt-6 mb-1 text-sm font-semibold">Tool trust</h3>
            <p className="mb-2 text-xs text-muted">Default: tools inside the work folder run, PowerShell and deletes ask. "Allow" never asks; "deny" refuses. Shell: PowerShell.</p>
            {TOOLS.map((tool) => {
              const cur = ((p.tool_trust ?? {}) as Record<string, string>)[tool] ?? "";
              return (
                <Row key={tool} label={tool}>
                  <select aria-label={`Trust ${tool}`} value={cur} onChange={(e) => set(`tool_trust.${tool}`, e.target.value || null)} className={fieldCls}>
                    <option value="">Default</option><option value="allow">Allow</option><option value="ask">Ask</option><option value="deny">Deny</option>
                  </select>
                </Row>
              );
            })}
          </>
        )}
        {page === "API" && (
          <>
            <Row label="API port" hint={`${eng?.port_user ? `Port ${eng.wanted_port} is used by ${eng.port_user}, so Hey uses ${port} now. ` : ""}Apps call ${base}. 1024–65535.`}><Field label="API port" width="w-24" value={t("api_port")} onSave={(v) => set("api_port", v)} /></Row>
            <Row label="Keep the API on (background mode)" hint={<>Starts the Hey engine hidden when you log in, so apps and the CLI can use the API at {base} with the app closed. Quit then only unloads the model. Uses no RAM until a model loads.</>}>
              {moved(p.system.background)}<Switch label="Keep the API on" on={p.system.background !== "off"} onChange={(on) => sys("background", on)} />
            </Row>
            <Row label="Other PCs on the network" hint="Off: only this PC. On: other PCs need the API key, and Windows Firewall asks once to allow Hey.">
              <Switch label="Other PCs on the network" on={b("lan_access")} onChange={async (on) => { if (on && !key) await prefs.newKey(); set("lan_access", on); }} />
            </Row>
            <Row label="API key" hint={key ? "Apps send it as: Authorization: Bearer <key>" : "No key: apps on this PC need none."}>
              {key && <code className="max-w-48 truncate rounded bg-panel px-2 py-1 text-xs">{key.slice(0, 8)}…</code>}
              {key && <CopyButton text={key} label="Copy API key" />}
              <Button onClick={async () => { await prefs.newKey(); await load(); toast("New API key made. Apps with the old key stop working."); }}>{key ? "New key" : "Make a key"}</Button>
              {key && !b("lan_access") && <Button onClick={() => setRemoving({ name: "API key", text: "Then every app on this PC can use the API without a key.", run: () => set("api_key", null) })}>Remove</Button>}
            </Row>
            <Row label="Web pages that may call the API" hint="Origins, comma separated, for example http://localhost:3000. Other web pages get 403.">
              <Field label="Allowed origins" width="w-72" value={((p.allowed_origins as string[]) ?? []).filter((o) => !o.startsWith("tauri://") && o !== "http://tauri.localhost").join(", ")} onSave={(v) => set("allowed_origins", v || null)} />
            </Row>
            <Row label="Strict mode" hint="Unsupported parameters give an error instead of a warning."><Switch label="Strict mode" on={b("strict_mode")} onChange={(on) => set("strict_mode", on)} /></Row>
            <Row label="Lock model" hint="Apps get 409 model_busy instead of switching away from the model in use."><Switch label="Lock model" on={b("lock_model")} onChange={(on) => set("lock_model", on)} /></Row>
            <Row label="Allow image URLs" hint="Hey downloads http(s) image URLs that apps send (public addresses only). Off: only images sent as data."><Switch label="Allow image URLs" on={b("allow_image_urls")} onChange={(on) => set("allow_image_urls", on)} /></Row>
            <h3 className="mt-6 mb-2 text-sm font-semibold">Example code</h3>
            {examples.map(([name, code]) => (
              <div key={name} className="mb-3">
                <div className="mb-1 flex items-center justify-between text-xs text-muted">{name}<CopyButton text={code} label={`Copy ${name} example`} /></div>
                <pre className="overflow-x-auto rounded-lg bg-panel p-3 text-xs">{code}</pre>
              </div>
            ))}
          </>
        )}
        {page === "CLI" && (
          <>
            <Row label="Add hey to PATH" hint={<>New terminals can run <code>hey</code> from any folder. Adds {p.system.cli_dir} to your user PATH only.</>}>
              <Switch label="Add hey to PATH" on={p.system.path} onChange={(on) => sys("path", on)} />
            </Row>
            <Row label="Tools on by default" hint="Like hey -x on every question: the model can use this PC. PowerShell and deletes ask first."><Switch label="CLI tools on by default" on={b("cli_tools")} onChange={(on) => set("cli_tools", on)} /></Row>
            <Row label="Thinking on in the CLI" hint="For models that can think. --think and --no-think change it for one question."><Switch label="Thinking on in the CLI" on={b("cli_thinking")} onChange={(on) => set("cli_thinking", on)} /></Row>
          </>
        )}
        {page === "Images" && (
          <>
            <Row label="Image model" hint={imgModels.length ? "Used by chats, the CLI (hey image) and the API." : "No image model yet. Get one on the Models page (Image models)."}>
              <select aria-label="Image model" value={t("image_model")} onChange={(e) => set("image_model", e.target.value || null)} className={cn(fieldCls, "max-w-60")}>
                <option value="">The first one ({imgModels[0]?.id ?? "none"})</option>
                {imgModels.map((m) => <option key={m.id} value={m.id}>{m.id}</option>)}
              </select>
            </Row>
            <Row label="Size" hint="Width x height, 256–1024, multiples of 64. SD-Turbo is made for 512x512; bigger takes much longer.">
              <select aria-label="Picture size" value={t("image_size")} onChange={(e) => set("image_size", e.target.value)} className={fieldCls}>
                {[...new Set(["512x512", "768x512", "512x768", "768x768", t("image_size")])].map((x) => <option key={x}>{x}</option>)}
              </select>
            </Row>
            <Row label="Steps" hint="default = what the model is made for (1 for SD-Turbo). Each extra step adds about 15 s here."><Field label="Picture steps" width="w-24" value={p.image_steps === 0 ? "default" : t("image_steps")} onSave={(v) => set("image_steps", v)} /></Row>
            <Row label="Seed" hint="random = a new picture each time. A number gives the same picture for the same prompt."><Field label="Picture seed" width="w-32" value={p.image_seed == null ? "random" : t("image_seed")} onSave={(v) => set("image_seed", v)} /></Row>
            <Row label="Leave out" hint="What pictures should not show, for example: blurry, text, watermark."><Field label="Negative prompt" width="w-64" value={t("image_negative")} onSave={(v) => set("image_negative", v || null)} /></Row>
            <Row label="Save pictures to" hint={p.paths.images}>
              <Button onClick={() => prefs.openDir("images")}>Open</Button>
              <Button onClick={async () => { const f = await prefs.pickFolder(); if (f) set("images_dir", f); }}>Change…</Button>
              {t("images_dir") && <Button onClick={() => set("images_dir", null)}>Default</Button>}
            </Row>
            <Row label="Read formulas in pictures" hint="For maths and physics questions: powers, fractions and integrals in an attached picture reach models that cannot see. Works on this PC. Download: 200 MB. Always check the formulas before you send.">
              {formulas?.ready ? <span className="text-sm text-muted">Installed</span>
                : fjobs.some((d) => d.state === "running" || d.state === "verifying") ? <span role="status" className="text-sm text-muted tabular-nums">{Math.min(99, Math.round(fjobs.reduce((n, d) => n + d.done, 0) / 2e6))}%</span>
                : <>{fbad && <span className="text-sm text-danger">{fbad.error ?? "The download stopped."}</span>}<Button disabled={!formulas} onClick={getFormulas}>{fbad ? "Try again" : "Download"}</Button></>}
            </Row>
            <p className="pt-2 text-xs text-muted">Pictures are made on this PC with stable-diffusion.cpp. The image model loads on the first picture and unloads after the idle time, like chat models.</p>
          </>
        )}
        {page === "Voice" && (
          <>
            <Row label="Voice input" hint="A mic button in the chat box. Speech becomes text on this PC (whisper.cpp); the audio stays in memory and is never saved or sent."><Switch label="Voice input" on={b("voice")} onChange={(on) => set("voice", on)} /></Row>
            <Row label="Voice model" hint={vinfo?.models.length ? "English only." : "No voice model yet. Download one below."}>
              <select aria-label="Voice model" value={vinfo?.model ?? ""} onChange={(e) => set("voice_model", e.target.value || null)} className={fieldCls}>
                {!vinfo?.models.length && <option value="">none</option>}
                {vinfo?.models.map((m) => <option key={m.file} value={m.file}>{m.file} ({gb(m.size)})</option>)}
              </select>
            </Row>
            {VOICE_MODELS.map((m) => {
              const d = vdl.find((x) => x.id === `voice-models/${m.file}`);
              const have = vinfo?.models.some((x) => x.file === m.file);
              return (
                <Row key={m.file} label={`Download ${m.name}`} hint={`${m.note} ${vsizes[m.file] ? gb(vsizes[m.file]) : ""}`}>
                  {have ? <span className="text-sm text-muted">Installed</span>
                    : d && d.state !== "done" ? <span className="text-sm text-muted tabular-nums">{d.state === "running" ? `${Math.round((d.done / (d.size || 1)) * 100)}%` : d.state[0].toUpperCase() + d.state.slice(1)}</span>
                    : <Button onClick={() => modelApi.download({ repo: VOICE_REPO, file: m.file, kind: "voice" }).catch((e) => setErr(String(e)))}>Download</Button>}
                </Row>
              );
            })}
            <Row label="Voice models folder"><Button onClick={() => prefs.openDir("voice_models")}>Open</Button></Row>
            <Row label="Microphone" hint="The Windows default, or a microphone by name.">
              <select aria-label="Microphone" value={t("voice_device")} onChange={(e) => set("voice_device", e.target.value || null)} className={cn(fieldCls, "max-w-60")}>
                <option value="">Windows default</option>
                {vinfo?.devices.map((d) => <option key={d} value={d}>{d}</option>)}
              </select>
            </Row>
            <Row label="Longest recording" hint="Seconds (10–600). The recording stops and turns into text by itself."><Field label="Longest recording" width="w-24" value={t("voice_max_secs")} onSave={(v) => set("voice_max_secs", v)} /></Row>
          </>
        )}
        {page === "Engine" && (
          <>
            <EngineBuilds />
            <EngineCompare />
            <Row label="CPU threads" hint="auto = physical cores (best on most PCs), or 1–64."><Field label="CPU threads" width="w-24" value={p.threads === 0 ? "auto" : t("threads")} onSave={(v) => set("threads", v)} /></Row>
            <Row label="Use the graphics card for chats" hint={gpu ? `In use: ${gpu}. On an old card, chats can be slower: compare with it off. Turn it off also if models do not load or Hey stops.` : "On by itself when this PC has a dedicated graphics card with 4 GB or more. Built-in graphics are slower than the processor, so Hey never uses them."}><Switch label="Use the graphics card for chats" on={(p.gpu as boolean | null) ?? !!gpu} onChange={(on) => set("gpu", on)} /></Row>
            <Row label="Use the graphics card for pictures" hint={card ? `${card.name}: pictures are 2 to 3 times faster on a card. It works at once, with no restart. If a picture fails on the card, Hey makes it on the processor.` : "This PC has no dedicated graphics card, so the processor makes the pictures."}><Switch label="Use the graphics card for pictures" on={!!card && ((p.gpu_images as boolean | null) ?? card.good)} onChange={(on) => set("gpu_images", on)} disabled={!card} /></Row>
            <Row label="Load time limit" hint="Seconds a model may take to load (10–3600)."><Field label="Load time limit" width="w-24" value={t("load_timeout_secs")} onSave={(v) => set("load_timeout_secs", v)} /></Row>
            <Row label="Engine logs"><Button onClick={() => prefs.openDir("logs")}>Open logs folder</Button></Row>
          </>
        )}
        {page === "Downloads" && (
          <>
            <Row label="Continue downloads when Hey starts" hint="Unfinished model downloads (.part files) go on by themselves."><Switch label="Continue downloads" on={b("auto_resume_downloads")} onChange={(on) => set("auto_resume_downloads", on)} /></Row>
            <Row label="Hugging Face token" hint={p.hf_token ? "Saved in Windows Credential Manager. Sent only to huggingface.co, for gated models." : "Optional, for gated models. Saved in Windows Credential Manager, not in a file."}>
              <Field label="Hugging Face token" secret placeholder={p.hf_token ? "••••••" : "hf_…"} value="" onSave={async (v) => { if (!v) return; try { await prefs.hfToken(v); await load(); toast("The token is saved."); } catch (e) { setErr(String(e)); } }} />
              {p.hf_token && <Button onClick={() => setRemoving({ name: "Hugging Face token", text: "Hey then cannot download locked models.", run: async () => { await prefs.hfToken(null); await load(); } })}>Remove</Button>}
            </Row>
            <p className="pt-2 text-xs text-muted">A download's .part file sits next to the model in the models folder, so the finished file needs no copy.</p>
          </>
        )}
        {page === "About" && (
          <>
            <AppUpdate version={p.version} />
            <Row label="Look for a new version once a day" hint="Asks GitHub and shows a Windows notification. Hey sends nothing about you, and installs only when you click Update."><Switch label="Look for a new version" on={b("update_check")} onChange={(on) => set("update_check", on)} /></Row>
            <Row label="Licenses" hint="llama.cpp (MIT), stable-diffusion.cpp (MIT), whisper.cpp (MIT), ONNX Runtime (MIT), PP-OCRv6 (Apache-2.0), Pix2Text 1.5 (reader MIT, finder AGPL-3.0; an extra download, not part of Hey), cpal (Apache-2.0), Tauri (MIT/Apache-2.0), React (MIT), pdf-extract (MIT), and others in the LICENSES folder next to Hey.exe."><span /></Row>
            <Row label="Chats and settings" hint={p.paths.data}><Button onClick={() => prefs.openDir("data")}>Open folder</Button></Row>
            <Row label="Automatic backups" hint="Hey copies your chats and settings once a day and keeps the last 5 copies. If the chat file is damaged, the chats of the newest copy come back by themselves. Pictures, models and the Hugging Face token are not in it."><Switch label="Automatic backups" on={b("chat_backup")} onChange={(on) => set("chat_backup", on)} /></Row>
            {b("chat_backup") && (
              <Row label="Backup folder" hint={<>
                <span className="block [overflow-wrap:anywhere]">{backup?.dir ?? t("backup_dir")}</span>
                <span className="block">{!backup ? "Checking…" : backup.last ? `Last backup: ${when(backup.last)}` : "No backup yet."}</span>
                {backup?.error && <span role="alert" className="block text-danger">The backup failed: {backup.error}</span>}
                <span className="mt-1 block">It can be in OneDrive or another cloud folder. The copies are not encrypted and hold your API keys, so pick a private folder, and a different one for each PC.</span>
              </>}>
                <Button onClick={() => prefs.openDir("backups").catch((e) => setErr(String(e)))}>Open folder</Button>
                {t("backup_dir") && <Button onClick={() => set("backup_dir", null)}>Use default</Button>}
                <Button onClick={() => prefs.pickFolder().then((d) => { if (d) set("backup_dir", d); })}>Choose folder</Button>
              </Row>
            )}
            <Row label="Restore a backup" hint="Brings back the chats and settings of a backup. Hey saves the present ones first."><Button onClick={() => setRestoring(true)}>Restore…</Button></Row>
            {restoring && <RestoreBackup onClose={() => setRestoring(false)} />}
            {texts && (
              <Row label="Temporary files" hint="Texts that models have read, logs, and the cache of the window (it goes when Hey starts again). Your chats, pictures and models stay. The next message with each model takes longer, once.">
                <span className="text-sm text-muted">{gb(texts.bytes)}</span>
                <Button disabled={!texts.bytes || texts.busy} onClick={() => setTexts({ ...texts, ask: true })}>{texts.busy ? "Deleting…" : "Delete now"}</Button>
              </Row>
            )}
            <Confirm open={!!texts?.ask} onOpenChange={(o) => !o && setTexts((x) => x && { ...x, ask: false })} title="Delete the temporary files?" action="Delete"
              text={`This frees ${gb(texts?.bytes ?? 0)}. A loaded model unloads first. Your chats and models stay. Apps like AgentDesk must read their long texts again, which can take many minutes.`}
              onConfirm={() => {
                setErr(null);
                setTexts((x) => x && { ...x, ask: false, busy: true });
                modelApi.deleteReadTexts().then((bytes) => { setTexts({ bytes }); toast("The temporary files are deleted. The window cache goes when Hey starts again."); }, (e) => { setErr(e instanceof Error ? e.message : String(e)); setTexts((x) => x && { ...x, busy: false }); });
              }} />
            <Row label="Before you delete Hey" hint="Removes Hey from PATH and from login, stops the engine and quits. Then you can delete the Hey folder.">
              <Button onClick={() => setCleaning(true)}>Clean up…</Button>
            </Row>
            <Confirm open={cleaning} onOpenChange={setCleaning} title="Clean up and quit Hey?" action="Clean up and quit"
              text="Hey leaves PATH and login, and quits. Your models stay in the Hey folder."
              onConfirm={() => prefs.cleanup(wipe).catch((e) => setErr(String(e)))}>
              <label className="mt-3 flex items-center gap-2 text-sm"><input type="checkbox" checked={wipe} onChange={(e) => setWipe(e.target.checked)} />Also delete my chats, settings and saved pictures for good</label>
              {t("backup_dir") && <p className="mt-2 text-xs text-muted">The backups in {t("backup_dir")} stay. Delete them yourself if you do not want them.</p>}
            </Confirm>
          </>
        )}
        <Confirm open={!!removing} onOpenChange={(o) => !o && setRemoving(null)} title={`Remove the ${removing?.name}?`} text={`${removing?.text} Hey does not keep a copy.`} action="Remove" onConfirm={() => removing!.run()} />
      </section>
    </div>
  );
}
