import { memo, useEffect, useState, type ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import { Check, Copy, Eye } from "lucide-react";
import { win } from "../lib/api";
import { isPage, pageOf } from "../lib/preview";
import { IconButton, Modal } from "./ui";
import type { HighlighterCore } from "shiki/core";

// Code colors: a small set of languages, JS regex engine (no WebAssembly), loaded on first use.
const LANGS: Record<string, () => Promise<unknown>> = {
  javascript: () => import("shiki/langs/javascript.mjs"),
  typescript: () => import("shiki/langs/typescript.mjs"),
  tsx: () => import("shiki/langs/tsx.mjs"),
  jsx: () => import("shiki/langs/jsx.mjs"),
  python: () => import("shiki/langs/python.mjs"),
  rust: () => import("shiki/langs/rust.mjs"),
  bash: () => import("shiki/langs/bash.mjs"),
  powershell: () => import("shiki/langs/powershell.mjs"),
  json: () => import("shiki/langs/json.mjs"),
  html: () => import("shiki/langs/html.mjs"),
  css: () => import("shiki/langs/css.mjs"),
  sql: () => import("shiki/langs/sql.mjs"),
  c: () => import("shiki/langs/c.mjs"),
  cpp: () => import("shiki/langs/cpp.mjs"),
  csharp: () => import("shiki/langs/csharp.mjs"),
  java: () => import("shiki/langs/java.mjs"),
  go: () => import("shiki/langs/go.mjs"),
  php: () => import("shiki/langs/php.mjs"),
  yaml: () => import("shiki/langs/yaml.mjs"),
  toml: () => import("shiki/langs/toml.mjs"),
  markdown: () => import("shiki/langs/markdown.mjs"),
};
const ALIAS: Record<string, string> = { js: "javascript", ts: "typescript", py: "python", rs: "rust", sh: "bash", shell: "bash", zsh: "bash", ps1: "powershell", pwsh: "powershell", yml: "yaml", md: "markdown", "c++": "cpp", cs: "csharp", golang: "go" };

let core: Promise<HighlighterCore> | null = null;
const loaded = new Set<string>();

async function highlight(code: string, lang: string): Promise<string | null> {
  const name = ALIAS[lang] ?? lang;
  if (!LANGS[name]) return null;
  core ??= (async () => {
    const [{ createHighlighterCore }, { createJavaScriptRegexEngine }] = await Promise.all([import("shiki/core"), import("shiki/engine/javascript")]);
    return createHighlighterCore({ themes: [import("shiki/themes/github-light.mjs")], langs: [], engine: createJavaScriptRegexEngine() });
  })();
  const h = await core;
  if (!loaded.has(name)) {
    await h.loadLanguage((await LANGS[name]()) as never);
    loaded.add(name);
  }
  return h.codeToHtml(code, { lang: name, theme: "github-light" });
}

/** `icon`: only the icon, like the other buttons of a message; the label is its tooltip. */
export function CopyButton({ text, label = "Copy", icon }: { text: string; label?: string; icon?: boolean }) {
  const [done, setDone] = useState(false);
  const copy = () => navigator.clipboard.writeText(text).then(() => { setDone(true); setTimeout(() => setDone(false), 1200); });
  if (icon) return <IconButton label={done ? "Copied" : label} onClick={copy}>{done ? <Check size={14} /> : <Copy size={14} />}</IconButton>;
  return (
    <button
      aria-label={label}
      onClick={copy}
      className={smallBtn}
    >
      {done ? <Check size={14} /> : <Copy size={14} />} {done ? "Copied" : label}
    </button>
  );
}

const smallBtn = "inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted hover:bg-hover hover:text-ink";

/** Shows a page that the model wrote. It runs in a closed box: see `Preview` in main.rs. */
function PreviewButton({ code, answer }: { code: string; answer: string }) {
  const [url, setUrl] = useState<string | null>(null);
  return (
    <>
      <button onClick={() => win.preview(pageOf(code, answer)).then(setUrl, () => {})} className={smallBtn}><Eye size={14} /> Preview</button>
      <Modal open={!!url} onOpenChange={(o) => !o && setUrl(null)} title="Preview" big>
        <iframe title="Preview of the page" src={url ?? undefined} sandbox="allow-scripts allow-forms" referrerPolicy="no-referrer" className="h-[65vh] w-full rounded-lg border border-line bg-white" />
        <p className="mt-2 text-xs text-muted">The page runs in a closed box: no internet, no files, and it forgets what it saved. A page that loads parts from the internet can look wrong here.</p>
      </Modal>
    </>
  );
}

function CodeBlock({ code, lang, answer }: { code: string; lang: string; answer: string }) {
  const [html, setHtml] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    highlight(code, lang).then((h) => live && setHtml(h), () => live && setHtml(null));
    return () => { live = false; };
  }, [code, lang]);
  return (
    <div className="overflow-hidden rounded-lg border border-line bg-panel">
      <div className="flex items-center justify-between border-b border-line px-3 py-1">
        <span className="font-mono text-xs text-muted">{lang || "text"}</span>
        <span className="flex">
          {isPage(code, lang) && <PreviewButton code={code} answer={answer} />}
          <CopyButton text={code} label="Copy code" />
        </span>
      </div>
      {/* shiki output is escaped HTML built from the code text, with colors only */}
      {html ? <div className="[&_pre]:!bg-transparent" dangerouslySetInnerHTML={{ __html: html }} /> : <pre>{code}</pre>}
    </div>
  );
}

/** Models write math as \( \) and \[ \] too; remark-math reads only $$. Single $ stays text (money).
 *  Code (fenced or inline) is left as it is. */
export const mathToDollars = (t: string) =>
  t
    .split(/(```[\s\S]*?(?:```|$)|`[^`\n]*`)/)
    .map((part, i) =>
      i % 2 ? part : part.replace(/\\\[([\s\S]+?)\\\]/g, (_, m) => `\n$$\n${m.trim()}\n$$\n`).replace(/\\\(([\s\S]+?)\\\)/g, (_, m) => `$$${m}$$`),
    )
    .join("");

/** Models write <br> for a new line inside a table cell. Only this tag becomes real; all other HTML stays text. */
type Node = { type: string; value?: string; children?: Node[] };
const brToBreak = () => function walk(n: Node) {
  if (n.type === "html" && /^(<br\s*\/?>\s*)+$/i.test(n.value ?? "")) { n.type = "break"; delete n.value; }
  n.children?.forEach(walk);
};

export const Markdown = memo(function Markdown({ text: answer }: { text: string }) {
  return (
    <div className="prose-hey">
      <ReactMarkdown
        remarkPlugins={[remarkGfm, brToBreak, [remarkMath, { singleDollarTextMath: false }]]}
        rehypePlugins={[rehypeKatex]}
        components={{
          pre: ({ children }) => <>{children}</>,
          code: ({ className, children }) => {
            const m = /language-([\w+-]+)/.exec(className ?? "");
            const text = String(children ?? "");
            if (m || text.includes("\n")) return <CodeBlock code={text.replace(/\n$/, "")} lang={m?.[1]?.toLowerCase() ?? ""} answer={answer} />;
            return <code>{children as ReactNode}</code>;
          },
          a: ({ href, children }) => <a href={href} title={href} onClick={(e) => { e.preventDefault(); if (href) win.openLink(href).catch(() => {}); }}>{children}</a>,
        }}
      >
        {mathToDollars(answer)}
      </ReactMarkdown>
    </div>
  );
});
