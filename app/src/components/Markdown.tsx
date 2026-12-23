import { memo, useEffect, useState, type ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import { Check, Copy } from "lucide-react";
import { win } from "../lib/api";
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

export function CopyButton({ text, label = "Copy" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      aria-label={label}
      onClick={() => navigator.clipboard.writeText(text).then(() => { setDone(true); setTimeout(() => setDone(false), 1200); })}
      className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted hover:bg-hover hover:text-ink"
    >
      {done ? <Check size={14} /> : <Copy size={14} />} {done ? "Copied" : label}
    </button>
  );
}

function CodeBlock({ code, lang }: { code: string; lang: string }) {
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
        <CopyButton text={code} label="Copy code" />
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

export const Markdown = memo(function Markdown({ text }: { text: string }) {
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
            if (m || text.includes("\n")) return <CodeBlock code={text.replace(/\n$/, "")} lang={m?.[1]?.toLowerCase() ?? ""} />;
            return <code>{children as ReactNode}</code>;
          },
          a: ({ href, children }) => <a href={href} title={href} onClick={(e) => { e.preventDefault(); if (href) win.openLink(href).catch(() => {}); }}>{children}</a>,
        }}
      >
        {mathToDollars(text)}
      </ReactMarkdown>
    </div>
  );
});
