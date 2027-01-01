const LABEL = String.raw`(\*\*(?:Final )?Answer:\*\*\s*)?`;
const BLOCK = new RegExp(String.raw`^\s*${LABEL}<(think|thought)>(\s*)([\s\S]*?)</\2>\s*`);
const ANSWER = new RegExp(String.raw`^${LABEL}<answer>(?:\s*\n\s*|(?=\S))`);

/** An answer saved with think tags at its start: the thought in them, and the answer without them.
 *  New answers have none: the engine takes them off (think.rs, same rules). */
export function splitThought(s: string): { thought: string; text: string } {
  const thoughts: string[] = [];
  let text = s;
  for (let m; (m = BLOCK.exec(text)); text = text.slice(m[0].length)) {
    const [, label, , space, words] = m;
    if ((label && !thoughts.length) || (words && !space.includes("\n"))) break; // a sentence about the tag
    if (words) thoughts.push(words.trim());
  }
  if (thoughts.length && ANSWER.test(text)) text = text.replace(ANSWER, "").replace(/\s*<\/answer>\s*$/, "");
  return { thought: thoughts.join("\n\n"), text };
}
