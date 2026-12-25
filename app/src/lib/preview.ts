/** A code block that is a page (or a drawing) a browser can show. */
export const isPage = (code: string, lang: string) => ["html", "htm", "svg"].includes(lang) || (!lang && /^\s*<(!doctype html|html)\b/i.test(code));

const local = /^(?![a-z][a-z\d+.-]*:|\/\/)/i;

/** The page with the CSS and JavaScript blocks of the same answer in it. Models often write three blocks and link them
 *  by file name; there are no files, so the links are replaced. Each block is used once, in the order of the answer. */
export function pageOf(code: string, answer: string): string {
  const blocks = (names: string) => [...answer.matchAll(new RegExp("```(?:" + names + ")[ \\t]*\\n([\\s\\S]*?)```", "gi"))].map((m) => m[1]);
  const css = blocks("css"), js = blocks("javascript|js");
  return code
    .replace(/<link\b[^>]*\bhref=["']([^"']+\.css)["'][^>]*>/gi, (tag, href) => (css.length && local.test(href) ? `<style>\n${css.shift()}</style>` : tag))
    // Deferred like a script at the end of the page: the parts it looks for must be there.
    .replace(/<script\b[^>]*\bsrc=["']([^"']+)["'][^>]*>\s*<\/script>/gi, (tag, src) => {
      if (!js.length || !local.test(src)) return tag;
      const body = js.shift()!.replace(/<\/script/gi, "<\\/script");
      return /\b(defer|type=["']module["'])/i.test(tag) ? `<script>addEventListener("DOMContentLoaded", () => {\n${body}\n});</script>` : `<script>\n${body}</script>`;
    });
}
