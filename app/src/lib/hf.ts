import type { HfFile, HfInfo } from "./types";

/** One thing to download: a file, or all parts of a split model ("-00001-of-00003.gguf"). */
export type HfGroup = { name: string; files: string[]; size: number; reader: boolean };

export function groupFiles(files: HfFile[]): HfGroup[] {
  const groups = new Map<string, HfGroup>();
  for (const f of files) {
    const split = /^(.*)-\d{5}-of-(\d{5})\.gguf$/i.exec(f.file);
    const key = split ? `${split[1]}/${split[2]}` : f.file;
    const name = (split ? split[1] : f.file).split("/").pop()!;
    const g = groups.get(key) ?? { name, files: [], size: 0, reader: /^mmproj/i.test(name) };
    g.files.push(f.file);
    g.size += f.size;
    groups.set(key, g);
  }
  return [...groups.values()].sort((a, b) => Number(a.reader) - Number(b.reader) || a.size - b.size);
}

/** A file name says how much the model was made smaller ("Q4_K_M" = about 4 bits per number). Fewer bits: smaller and
 * faster, but worse answers. Null: the name does not say it. */
export function quantHint(name: string): string | null {
  const bits = quantBits(name);
  if (bits === null) return null;
  return bits <= 2 ? "Smallest, weak answers" : bits === 3 ? "Small, lower quality" : bits === 4 ? "Good balance" : bits <= 6 ? "Better quality, bigger" : bits === 8 ? "Near full quality, big" : "Full quality, very big";
}

const quantBits = (name: string) => {
  const m = /(?:^|[-._])(?:I?Q(\d)|(B?F16|F32))(?=[-._]|$)/i.exec(name);
  return m ? (m[2] ? 16 : Number(m[1])) : null;
};

/** The one file to suggest: of the files that run well on this PC, the Q4 one; with no Q4, the next better one (Q5, Q6),
 * then Q3, then Q8 and up. Of two with the same bits, the bigger (Q4_K_M before IQ4_XS). Null: no file runs well. */
export function bestFile(groups: HfGroup[], runsWell: (size: number) => boolean): HfGroup | null {
  const order = [4, 5, 6, 3, 8, 16, 2, 1];
  const ok = groups.filter((g) => !g.reader && quantBits(g.name) !== null && runsWell(g.size));
  const rank = (g: HfGroup) => order.indexOf(quantBits(g.name)!) + (order.includes(quantBits(g.name)!) ? 0 : 99);
  return [...ok].sort((a, b) => rank(a) - rank(b) || b.size - a.size)[0] ?? null;
}

/** Hugging Face reads the number from one file of the repo, sometimes a small helper file. Then it cannot fit the biggest model file. */
export const saneTotal = (total: number | null, groups: HfGroup[]) => {
  const big = Math.max(0, ...groups.filter((g) => !g.reader).map((g) => g.size));
  return total && big / total > 0.2 && big / total < 4.5 ? total : null;
};

/** A model that is not MoE reads its whole file for each word, so its size decides the speed: 1.1 GB gave 15 tokens per
 * second on a laptop processor. The measured speed on this PC counts more: 10 tokens per second is good (user rule).
 * Same rule as `slow_note` in validate.rs. */
export const slowDense = (m: { moe?: boolean | null; size: number | null; tps?: number | null }) => m.moe === false && (m.size === null || m.size > 3e9) && !(m.tps && m.tps >= 10);

/** What a found model can do, from its facts and its name. */
export const repoTags = (repo: string, i: Pick<HfInfo, "moe" | "thinking" | "tools">, groups: HfGroup[]) => [
  i.moe && "MoE", i.thinking && "Thinking", i.tools && "Tools", groups.some((g) => g.reader) && "Vision",
  /abliterated|uncensored/i.test(repo) && "Uncensored", /(^|[^a-z])(code|coder|coding)([^a-z]|$)/i.test(repo) && "Coding",
].filter((t) => typeof t === "string");
