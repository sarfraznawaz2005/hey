import { useEffect, useState, type ReactNode } from "react";
import { engineStatus, images, models as modelApi, prefs, voice, type ImageModel, type Prefs, type VoiceInfo } from "../lib/api";
import { VOICE_MODELS, VOICE_REPO } from "../lib/voice";
import type { Download } from "../lib/types";
import type { ModelInfo } from "../lib/types";
import { Button, Confirm, gb } from "./ui";
import { CopyButton } from "./Markdown";
import { AppUpdate } from "./AppUpdate";
import { EngineBuilds } from "./EngineBuilds";
import { cn } from "../lib/cn";

const PAGES = ["General", "Models", "Images", "Voice", "API", "CLI", "Background", "Engine", "Downloads", "About"] as const;
type Page = (typeof PAGES)[number];
const TOOLS = ["run_shell", "read_file", "write_file", "edit_file", "list_dir", "find_files", "search_text", "make_dir", "move_path", "delete_path", "get_system_info", "web_search", "web_fetch"];
const PARAMS: [string, string][] = [["temperature", "0–2"], ["top_p", "0–1"], ["top_k", "0–200"], ["min_p", "0–1"], ["repeat_penalty", "0.5–2"]];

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

function Switch({ label, on, onChange, disabled }: { label: string; on: boolean; onChange: (on: boolean) => void; disabled?: boolean }) {
  return (
    <button role="switch" aria-checked={on} aria-label={label} disabled={disabled} onClick={() => onChange(!on)}
      className={cn("relative h-5 w-9 rounded-full transition-colors disabled:opacity-50", on ? "bg-accent" : "bg-line")}>
      <span className={cn("absolute top-0.5 size-4 rounded-full bg-white shadow transition-[left]", on ? "left-4.5" : "left-0.5")} />
    </button>
  );
}

/** A text box that saves on Enter or when it loses focus, only if the text changed. */
function Field({ label, value, onSave, placeholder, width = "w-48", secret }: { label: string; value: string; onSave: (v: string) => void; placeholder?: string; width?: string; secret?: boolean }) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  const save = () => v !== value && onSave(v);
  return (
    <input aria-label={label} value={v} placeholder={placeholder} type={secret ? "password" : "text"} onChange={(e) => setV(e.target.value)} onBlur={save}
      onKeyDown={(e) => e.key === "Enter" && save()} className={cn("h-8 rounded-lg border border-line bg-bg px-2 text-sm", width)} />
  );
}

export function SettingsPage({ models, toast, start = "General" }: { models: ModelInfo[]; toast: (t: string) => void; start?: Page }) {
  const [p, setP] = useState<Prefs | null>(null);
  const [page, setPage] = useState<Page>(start);
  const [restart, setRestart] = useState<string[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [imgModels, setImgModels] = useState<ImageModel[]>([]);
  const [vinfo, setVinfo] = useState<VoiceInfo | null>(null);
  const [vsizes, setVsizes] = useState<Record<string, number>>({});
  const [cleaning, setCleaning] = useState(false);
  const [eng, setEng] = useState<Awaited<ReturnType<typeof engineStatus>> | null>(null);
  const gpu = eng?.gpu ?? null;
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
    <select aria-label={label} value={t(k)} onChange={(e) => set(k, e.target.value || null)} className="h-8 max-w-56 rounded-lg border border-line bg-bg px-1 text-sm">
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
            <Button onClick={async () => { setErr(null); try { await prefs.restartEngine(); setRestart([]); toast("Engine restarted"); } catch (e) { setErr(String(e)); } }}>Restart engine</Button>
          </div>
        )}
        {page === "General" && (
          <>
            <Row label="Start Hey at login" hint="Hey starts in the tray when you log in to Windows.">{moved(p.system.login)}<Switch label="Start Hey at login" on={p.system.login !== "off"} onChange={(on) => sys("login", on)} /></Row>
            <Row label="Start minimized to the tray" hint="Hey opens no window when it starts. Click its icon near the clock to open it."><Switch label="Start minimized to the tray" on={b("start_in_tray")} onChange={(on) => set("start_in_tray", on)} /></Row>
            <Row label="Close button hides to the tray" hint="Off: the close button quits Hey."><Switch label="Close button hides to the tray" on={b("close_to_tray")} onChange={(on) => set("close_to_tray", on)} /></Row>
            <Row label="Global hotkey" hint="Opens the quick window from any app, for example Alt+Space. Empty = off. Used after Hey restarts."><Field label="Global hotkey" value={t("global_hotkey")} placeholder="off" onSave={(v) => set("global_hotkey", v || null)} /></Row>
            <Row label="Selected text hotkey" hint="Select text in any app and press this key: Hey can explain, translate or rewrite it. Empty = off. Used after Hey restarts."><Field label="Selected text hotkey" value={t("selection_hotkey")} placeholder="off" onSave={(v) => set("selection_hotkey", v || null)} /></Row>
            <Row label="Keep the model loaded while Hey runs" hint="The model you used last stays in RAM, also when Hey is hidden in the tray. It unloads when you quit Hey, unload it yourself, or use another model."><Switch label="Keep the model loaded while Hey runs" on={p.idle_unload_minutes === 0} onChange={(on) => set("idle_unload_minutes", on ? "never" : "5")} /></Row>
            {p.idle_unload_minutes !== 0 && <Row label="Unload the model after" hint="Minutes without use (1–120), when no Hey window is open. Frees the RAM."><Field label="Unload after minutes" width="w-24" value={t("idle_unload_minutes")} onSave={(v) => set("idle_unload_minutes", v)} /></Row>}
            <Row label="Ask before deleting a chat or message"><Switch label="Ask before deleting a chat or message" on={b("confirm_delete")} onChange={(on) => set("confirm_delete", on)} /></Row>
          </>
        )}
        {page === "Models" && (
          <>
            <Row label="Models folder" hint={t("models_dir") || "The models folder next to Hey.exe"}>
              <Button onClick={async () => { const f = await prefs.pickFolder(); if (f) set("models_dir", f); }}>Change…</Button>
              {t("models_dir") && <Button onClick={() => set("models_dir", null)}>Default</Button>}
            </Row>
            <Row label="Default model for the CLI">{modelSelect("cli_default_model", "Default model for the CLI")}</Row>
            <Row label="Default model for the API" hint="Used when a request names no model.">{modelSelect("api_default_model", "Default model for the API")}</Row>
            <Row label="Read ahead" hint="Hey loads the model and reads the open chat, and long texts you paste, before you press Enter. Answers start sooner, but it uses the RAM and the processor earlier."><Switch label="Read ahead" on={b("read_ahead")} onChange={(on) => set("read_ahead", on)} /></Row>
            <Row label="Two models at once" hint="Keeps 2 small models loaded, for example one for the CLI and one for chats. The RAM check counts both."><Switch label="Two models at once" on={p.models_max === 2} onChange={(on) => set("models_max", on ? 2 : 1)} /></Row>
            <Row label="Default context" hint="Tokens a model can see (512 and up). Each model can have its own on the Models page."><Field label="Default context" width="w-24" value={t("default_ctx")} onSave={(v) => set("default_ctx", v)} /></Row>
            <Row label="Load even when the RAM check fails" hint="Windows may then use the page file and get very slow."><Switch label="Load anyway" on={b("load_anyway")} onChange={(on) => set("load_anyway", on)} /></Row>
            <h3 className="mt-5 mb-1 text-sm font-medium">Sampler values for all models</h3>
            <p className="mb-2 text-xs text-muted">Empty = the model's own value. A model's values (Models page) and a chat's values come first.</p>
            {PARAMS.map(([k, range]) => (
              <Row key={k} label={k} hint={range}><Field label={k} width="w-24" placeholder="model" value={params[k] === undefined ? "" : String(params[k])} onSave={(v) => set(`param.${k}`, v || null)} /></Row>
            ))}
          </>
        )}
        {page === "API" && (
          <>
            <Row label="API port" hint={`${eng?.port_user ? `Port ${eng.wanted_port} is used by ${eng.port_user}, so Hey uses ${port} now. ` : ""}Apps call ${base}. 1024–65535.`}><Field label="API port" width="w-24" value={t("api_port")} onSave={(v) => set("api_port", v)} /></Row>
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
            <h3 className="mt-5 mb-2 text-sm font-medium">Example code</h3>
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
            <Row label="Web search without tools" hint="web_search and web_fetch work without -x and with the wrench off (CLI and app)."><Switch label="Web search without tools" on={b("web_tools")} onChange={(on) => set("web_tools", on)} /></Row>
            <Row label="Thinking on in the CLI" hint="For models that can think. --think and --no-think change it for one question."><Switch label="Thinking on in the CLI" on={b("cli_thinking")} onChange={(on) => set("cli_thinking", on)} /></Row>
            <Row label="Exa API key" hint={p.exa_api_key ? "Set. web_search tries Exa first." : "Optional. Without keys, web_search uses DuckDuckGo."}><Field label="Exa API key" secret placeholder={p.exa_api_key ? "••••••" : "none"} value="" onSave={(v) => v && set("exa_api_key", v)} />{b("exa_api_key") && <Button onClick={() => setRemoving({ name: "Exa API key", text: "Web search then works without Exa.", run: () => set("exa_api_key", null) })}>Remove</Button>}</Row>
            <Row label="Tavily API key" hint={p.tavily_api_key ? "Set. Used when Exa has no key or fails." : "Optional."}><Field label="Tavily API key" secret placeholder={p.tavily_api_key ? "••••••" : "none"} value="" onSave={(v) => v && set("tavily_api_key", v)} />{b("tavily_api_key") && <Button onClick={() => setRemoving({ name: "Tavily API key", text: "Web search then works without Tavily.", run: () => set("tavily_api_key", null) })}>Remove</Button>}</Row>
            <h3 className="mt-5 mb-1 text-sm font-medium">Tool trust</h3>
            <p className="mb-2 text-xs text-muted">Default: tools inside the work folder run, PowerShell and deletes ask. "Allow" never asks; "deny" refuses. Shell: PowerShell.</p>
            {TOOLS.map((tool) => {
              const cur = ((p.tool_trust ?? {}) as Record<string, string>)[tool] ?? "";
              return (
                <Row key={tool} label={tool}>
                  <select aria-label={`Trust ${tool}`} value={cur} onChange={(e) => set(`tool_trust.${tool}`, e.target.value || null)} className="h-8 rounded-lg border border-line bg-bg px-1 text-sm">
                    <option value="">Default</option><option value="allow">Allow</option><option value="ask">Ask</option><option value="deny">Deny</option>
                  </select>
                </Row>
              );
            })}
          </>
        )}
        {page === "Background" && (
          <Row label="Keep the API on (background mode)" hint={<>Starts the Hey engine hidden when you log in, so apps and the CLI can use the API at {base} with the app closed. Quit then only unloads the model. Uses no RAM until a model loads.</>}>
            {moved(p.system.background)}<Switch label="Keep the API on" on={p.system.background !== "off"} onChange={(on) => sys("background", on)} />
          </Row>
        )}
        {page === "Images" && (
          <>
            <Row label="Image model" hint={imgModels.length ? "Used by chats, the CLI (hey image) and the API." : "No image model yet. Get one on the Models page (Image models)."}>
              <select aria-label="Image model" value={t("image_model")} onChange={(e) => set("image_model", e.target.value || null)} className="h-8 max-w-60 rounded-lg border border-line bg-bg px-2 text-sm">
                <option value="">The first one ({imgModels[0]?.id ?? "none"})</option>
                {imgModels.map((m) => <option key={m.id} value={m.id}>{m.id}</option>)}
              </select>
            </Row>
            <Row label="Size" hint="Width x height, 256–1024, multiples of 64. SD-Turbo is made for 512x512; bigger takes much longer.">
              <select aria-label="Picture size" value={t("image_size")} onChange={(e) => set("image_size", e.target.value)} className="h-8 rounded-lg border border-line bg-bg px-2 text-sm">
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
            <p className="pt-2 text-xs text-muted">Pictures are made on this PC with stable-diffusion.cpp. The image model loads on the first picture and unloads after the idle time, like chat models.</p>
          </>
        )}
        {page === "Voice" && (
          <>
            <Row label="Voice input" hint="A mic button in the chat box. Speech becomes text on this PC (whisper.cpp); the audio stays in memory and is never saved or sent."><Switch label="Voice input" on={b("voice")} onChange={(on) => set("voice", on)} /></Row>
            <Row label="Voice model" hint={vinfo?.models.length ? "English only." : "No voice model yet. Download one below."}>
              <select aria-label="Voice model" value={vinfo?.model ?? ""} onChange={(e) => set("voice_model", e.target.value || null)} className="h-8 rounded-lg border border-line bg-bg px-2 text-sm">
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
                    : d && d.state !== "done" ? <span className="text-sm text-muted tabular-nums">{d.state === "running" ? `${Math.round((d.done / (d.size || 1)) * 100)} %` : d.state}</span>
                    : <Button onClick={() => modelApi.download({ repo: VOICE_REPO, file: m.file, kind: "voice" }).catch((e) => setErr(String(e)))}>Download</Button>}
                </Row>
              );
            })}
            <Row label="Microphone" hint="The Windows default, or a microphone by name.">
              <select aria-label="Microphone" value={t("voice_device")} onChange={(e) => set("voice_device", e.target.value || null)} className="h-8 max-w-60 rounded-lg border border-line bg-bg px-2 text-sm">
                <option value="">Windows default</option>
                {vinfo?.devices.map((d) => <option key={d} value={d}>{d}</option>)}
              </select>
            </Row>
            <Row label="Longest recording" hint="Seconds (10–600). The recording stops and turns into text by itself."><Field label="Longest recording" width="w-24" value={t("voice_max_secs")} onSave={(v) => set("voice_max_secs", v)} /></Row>
            <Row label="Voice models folder"><Button onClick={() => prefs.openDir("voice_models")}>Open</Button></Row>
          </>
        )}
        {page === "Engine" && (
          <>
            <EngineBuilds />
            <Row label="CPU threads" hint="auto = physical cores (best on most PCs), or 1–64."><Field label="CPU threads" width="w-24" value={p.threads === 0 ? "auto" : t("threads")} onSave={(v) => set("threads", v)} /></Row>
            <Row label="Use the graphics card" hint={gpu ? `In use: ${gpu}. Turn it off if models do not load or Hey stops.` : "Used when this PC has a real graphics card. Built-in graphics are slower than the processor, so Hey does not use them."}><Switch label="Use the graphics card" on={b("gpu")} onChange={(on) => set("gpu", on)} /></Row>
            <Row label="Load time limit" hint="Seconds a model may take to load (10–3600)."><Field label="Load time limit" width="w-24" value={t("load_timeout_secs")} onSave={(v) => set("load_timeout_secs", v)} /></Row>
            <Row label="Engine logs"><Button onClick={() => prefs.openDir("logs")}>Open logs folder</Button></Row>
          </>
        )}
        {page === "Downloads" && (
          <>
            <Row label="Continue downloads when Hey starts" hint="Unfinished model downloads (.part files) go on by themselves."><Switch label="Continue downloads" on={b("auto_resume_downloads")} onChange={(on) => set("auto_resume_downloads", on)} /></Row>
            <Row label="Hugging Face token" hint={p.hf_token ? "Saved in Windows Credential Manager. Sent only to huggingface.co, for gated models." : "Optional, for gated models. Saved in Windows Credential Manager, not in a file."}>
              <Field label="Hugging Face token" secret placeholder={p.hf_token ? "••••••" : "hf_…"} value="" onSave={async (v) => { if (!v) return; try { await prefs.hfToken(v); await load(); toast("Token saved"); } catch (e) { setErr(String(e)); } }} />
              {p.hf_token && <Button onClick={() => setRemoving({ name: "Hugging Face token", text: "Hey then cannot download locked models.", run: async () => { await prefs.hfToken(null); await load(); } })}>Remove</Button>}
            </Row>
            <p className="pt-2 text-xs text-muted">A download's .part file sits next to the model in the models folder, so the finished file needs no copy.</p>
          </>
        )}
        {page === "About" && (
          <>
            <AppUpdate version={p.version} />
            <Row label="Look for a new version once a day" hint="Asks GitHub and shows a Windows notification. Hey sends nothing about you, and installs only when you click Update."><Switch label="Look for a new version" on={b("update_check")} onChange={(on) => set("update_check", on)} /></Row>
            <Row label="Licenses" hint="llama.cpp (MIT), stable-diffusion.cpp (MIT), whisper.cpp (MIT), ONNX Runtime (MIT), PP-OCRv6 (Apache-2.0), cpal (Apache-2.0), Tauri (MIT/Apache-2.0), React (MIT), pdf-extract (MIT), and others in the LICENSES folder next to Hey.exe."><span /></Row>
            <Row label="Chats and settings" hint={p.paths.data}><Button onClick={() => prefs.openDir("data")}>Open folder</Button></Row>
            <Row label="Before you delete Hey" hint="Removes Hey from PATH and from login, stops the engine and quits. Then you can delete the Hey folder.">
              <Button onClick={() => setCleaning(true)}>Clean up…</Button>
            </Row>
            <Confirm open={cleaning} onOpenChange={setCleaning} title="Clean up and quit Hey?" action="Clean up and quit"
              text="Hey leaves PATH and login, and quits. Your models stay in the Hey folder."
              onConfirm={() => prefs.cleanup(wipe).catch((e) => setErr(String(e)))}>
              <label className="mt-3 flex items-center gap-2 text-sm"><input type="checkbox" checked={wipe} onChange={(e) => setWipe(e.target.checked)} />Also delete my chats, settings and saved pictures for good</label>
            </Confirm>
          </>
        )}
        <Confirm open={!!removing} onOpenChange={(o) => !o && setRemoving(null)} title={`Remove the ${removing?.name}?`} text={`${removing?.text} Hey does not keep a copy.`} action="Remove" onConfirm={() => removing!.run()} />
      </section>
    </div>
  );
}
