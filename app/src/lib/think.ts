/** An answer saved with an empty think pair at its start. New answers have none: the engine takes it off (think.rs). */
export const dropEmptyThink = (s: string) => s.replace(/^\s*<think>\s*<\/think>\s*/, "");
