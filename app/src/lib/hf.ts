import type { HfFile } from "./types";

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

/** Hugging Face reads the number from one file of the repo, sometimes a small helper file. Then it cannot fit the biggest model file. */
export const saneTotal = (total: number | null, groups: HfGroup[]) => {
  const big = Math.max(0, ...groups.filter((g) => !g.reader).map((g) => g.size));
  return total && big / total > 0.2 && big / total < 4.5 ? total : null;
};

/** A model that is not MoE reads its whole file for each word, so its size decides the speed: 1.1 GB gave 15 tokens per
 * second on a laptop processor. The measured speed on this PC counts more: 10 tokens per second is good (user rule).
 * Same rule as `slow_note` in validate.rs. */
export const slowDense = (m: { moe?: boolean | null; size: number | null; tps?: number | null }) => m.moe === false && (m.size === null || m.size > 3e9) && !(m.tps && m.tps >= 10);
