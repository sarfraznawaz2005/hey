// Writes the license texts of all libraries inside Hey.exe and hey.exe (Rust crates, npm packages) to one file.
// Usage: node scripts/licenses.mjs <file>. build.ps1 runs it after `npm ci` and the Rust build.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const cargo = (...args) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
const target = "x86_64-pc-windows-msvc";
const libs = [];

// `tree` knows what goes into the programs (no build or test tools), `metadata` knows the folders.
const used = new Set(cargo("tree", "--workspace", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}").split("\n").map((l) => l.split(" ").slice(0, 2).join(" ")));
for (const p of JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", target)).packages)
  if (p.source && used.has(`${p.name} v${p.version}`))
    libs.push({ name: `${p.name} ${p.version}`, license: p.license ?? (p.license_file && "see its text"), url: p.repository, dir: dirname(p.manifest_path) });

const app = join(root, "app");
for (const [path, p] of Object.entries(JSON.parse(readFileSync(join(app, "package-lock.json"), "utf8")).packages)) {
  const dir = join(app, path);
  if (!path || p.dev || !existsSync(dir)) continue; // optional packages for other systems are not installed
  const info = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  libs.push({ name: `${info.name} ${info.version}`, license: p.license ?? info.license, url: info.repository?.url ?? info.repository ?? info.homepage, dir });
}

const none = libs.filter((l) => !l.license).map((l) => l.name);
if (none.length || libs.length < 300) {
  console.error(none.length ? `No license named: ${none.join(", ")}` : `Only ${libs.length} libraries found.`);
  process.exit(1);
}

// Many libraries have the same text: it is written once, below their names.
const texts = new Map();
for (const l of libs) {
  const files = readdirSync(l.dir, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[cs]e|copying|notice|unlicense|ofl)/i.test(f.name));
  const text = files.map((f) => readFileSync(join(l.dir, f.name), "utf8").replace(/\r\n/g, "\n").trim()).join("\n\n");
  texts.set(text, [...(texts.get(text) ?? []), l]);
}
const line = "=".repeat(78);
const out = [`Hey uses these ${libs.length} libraries. Thank you to their authors.`];
for (const [text, group] of [...texts].sort((a, b) => b[1].length - a[1].length))
  out.push(line, ...group.map((l) => `${l.name} (${l.license})${l.url ? ` ${l.url}` : ""}`), "", text || "These packages hold no license text. The license is the one named above.");
writeFileSync(process.argv[2], out.join("\n") + "\n");
console.log(`${libs.length} libraries, ${texts.get("")?.length ?? 0} without a text of their own`);
