// Real-app QA: drives the running Hey window over the WebView2 debug port.
// Start the app with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333.
// Usage: node tests/desktop_qa.mjs <step> [arg]   (run from the repo root)
// HEY_QA_WIN=quick drives the quick window; the default is the full window ("main").
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
const require = createRequire(new URL("../app/package.json", import.meta.url));
const { chromium } = require("playwright-core");

const shots = join(process.env.TEMP, "claude-shots");
mkdirSync(shots, { recursive: true });
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${process.env.HEY_QA_PORT || 9333}`);
const label = (p) => p.evaluate(() => window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label).catch(() => null);
const pages = browser.contexts()[0].pages();
const want = process.env.HEY_QA_WIN || "main";
let page = null;
for (const p of pages) if ((await label(p)) === want) page = p;
if (!page) throw new Error(`No "${want}" window among ${pages.length} pages`);
const [step, arg] = process.argv.slice(2);
const out = (v) => console.log(typeof v === "string" ? v : JSON.stringify(v, null, 1));

const steps = {
  // Dev only: the same code path as a real tray click or menu item (no global mouse input).
  // arg: empty = click, "double", "close:main" (close button), or a menu id: open, new, settings, unload, copy_api, load:<model id>, quit.
  async tray() {
    await page.evaluate((action) => window.__TAURI_INTERNALS__.invoke("qa_tray", { action }), arg || "click");
    await page.waitForTimeout(900);
    await steps.windows();
  },
  // Which windows are visible, and where (physical pixels), from Rust.
  async windows() {
    out(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke("qa_windows")));
  },
  // Dev only: gives the OS focus to window arg ("main"), then reports.
  async focus() {
    await page.evaluate((l) => window.__TAURI_INTERNALS__.invoke("qa_windows", { focus: l }), arg);
    await page.waitForTimeout(400);
    await steps.windows();
  },
  // Safety of the Preview box (PLAN 59): a page the model wrote must not run Hey commands, in the box or in place of Hey's own page.
  // Run it on a build with the real CSP (cargo build -p hey-desktop --features tauri/custom-protocol).
  async preview_safe() {
    const home = page.url();
    const invoke = (c, a) => page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [c, a]);
    const name = `PROBE-${Date.now()}`;
    const code = (n) => `<p>x</p><script>try { __TAURI_INTERNALS__.invoke("create_chat", { chat: { title: "${n}", model: null, system_prompt: null, params: {}, thinking: null } }).catch(() => {}); } catch {}</script>`;
    const url = await invoke("preview_set", { html: code(name + "-box") });
    await page.evaluate((u) => { const f = document.createElement("iframe"); f.sandbox = "allow-scripts allow-forms"; f.src = u; document.body.append(f); }, url);
    await page.waitForTimeout(3000);
    const box = page.frames().find((f) => f.url() === url);
    const ran = (await box?.evaluate(() => document.body.innerText)) === "x";
    const top = await invoke("preview_set", { html: code(name + "-top") });
    await page.goto(top).catch((e) => out(String(e).split("\n")[0]));
    await page.waitForTimeout(3000);
    const shown = await page.evaluate(() => document.body?.innerText ?? "").catch(() => "");
    await page.goto(home);
    await page.waitForTimeout(3000);
    const made = (await invoke("list_chats", { query: null })).filter((c) => c.title.startsWith(name));
    for (const c of made) await invoke("delete_chat", { id: c.id });
    out({ "box loaded": ran, "shown in place of Hey": shown.slice(0, 60), "chats it made (must be none)": made.map((c) => c.title) });
  },
  async state() {
    out({ url: page.url(), main: (await page.locator("main").innerText()).slice(0, 1500), side: (await page.locator("aside").innerText()).slice(0, 600) });
  },
  async shot() {
    const p = join(shots, `${arg || "hey"}.png`);
    await page.screenshot({ path: p, scale: "css" });
    out(p);
  },
  async send() {
    // "LONG:<n>" sends n repeats of a sentence (context overflow test).
    const text = arg.startsWith("LONG:") ? "Summarize: " + "the cat sat on the mat and looked at the rain. ".repeat(Number(arg.slice(5))) : arg;
    await page.getByRole("textbox", { name: "Message" }).fill(text);
    await page.keyboard.press("Enter");
    out("sent");
  },
  async wait() {
    // Until no Stop button, max arg seconds.
    const until = Date.now() + Number(arg || 300) * 1000;
    await page.waitForTimeout(800);
    while (Date.now() < until && (await page.getByRole("button", { name: "Stop (Esc)" }).count())) await page.waitForTimeout(500);
    out(await page.locator("main").innerText());
  },
  async model() {
    await page.getByRole("button", { name: "Model", exact: true }).click();
    await page.getByRole("menuitem", { name: new RegExp(arg, "i") }).first().click();
    out("model " + arg);
  },
  async edit() {
    await page.locator('[data-testid="msg-user"]').last().hover();
    await page.getByRole("button", { name: "Edit and resend" }).last().click();
    await page.getByRole("textbox", { name: "Edit message" }).fill(arg);
    await page.getByRole("button", { name: "Save and send" }).click();
    out("edited");
  },
  async open() {
    await page.locator("aside").getByRole("button", { name: new RegExp(arg, "i") }).first().click();
    out("opened " + arg);
  },
  async search() {
    await page.keyboard.press("Control+k");
    await page.keyboard.insertText(arg);
    await page.waitForTimeout(600);
    out(await page.locator("aside nav").innerText());
    await page.getByRole("searchbox").fill("");
  },
  async menu() {
    // arg: "<chat title regex>|<menu item>"
    const [chat, item] = arg.split("|");
    await page.getByRole("button", { name: new RegExp("Actions for " + chat, "i") }).click();
    await page.getByRole("menuitem", { name: item }).click();
    await page.waitForTimeout(400);
    out(await page.locator("body").innerText());
  },
  async params() {
    // arg: "temperature=5" etc. Opens chat settings, types, reports errors and Save state.
    await page.keyboard.press("Control+,");
    const [k, v] = arg.split("=");
    await page.locator("#" + k).fill(v);
    const save = page.getByRole("button", { name: "Save", exact: true });
    out({ error: await page.locator(`#${k}-err`).textContent().catch(() => null), saveEnabled: await save.isEnabled() });
    if (await save.isEnabled()) await save.click();
    else await page.keyboard.press("Escape");
  },
  // Picks files in the composer's hidden file input (arg: paths joined with "|").
  async attach() {
    await page.getByTestId("file-input").setInputFiles(arg.split("|"));
    await page.waitForTimeout(1500);
    out(await page.getByRole("list", { name: "Attachments" }).innerText().catch(() => "no attachments"));
  },
  async click() {
    await page.getByRole("button", { name: arg }).last().click();
    out("clicked " + arg);
  },
  async eval() {
    out(await page.evaluate(arg));
  },
  async key() {
    await page.keyboard.press(arg);
    out("pressed " + arg);
  },
};
try {
  await steps[step]();
} finally {
  await browser.close().catch(() => {}); // only drops the debug connection; the app keeps running
}
