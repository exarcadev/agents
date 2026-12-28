// Writes src-tauri/THIRD-PARTY-LICENSES.txt: the licence texts of everything
// that ends up inside the Mac app (Rust crates, the UI's npm packages, its fonts
// and the Rust standard library). The app bundles that file.
//
//   node scripts/licenses.mjs           write the file (run after changing a dependency)
//   node scripts/licenses.mjs --check   exit 1 when the list or its intro is out of date
//
// Needs `npm run setup` first. Build tools and test-only packages are left
// out, because they aren't part of the app.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUT = path.join(root, "src-tauri/THIRD-PARTY-LICENSES.txt");
const TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"];
const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] });
const byName = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

/** Every crate linked into the app, for both kinds of Mac. */
function crates() {
  const found = new Map();
  for (const target of TARGETS) {
    const meta = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", target]));
    const packages = new Map(meta.packages.map((p) => [p.id, p]));
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    const todo = [meta.packages.find((p) => p.name === "exarca-agents" && !p.source).id];
    const seen = new Set();
    while (todo.length) {
      const id = todo.pop();
      if (seen.has(id)) continue;
      seen.add(id);
      const p = packages.get(id);
      // The changed copies in vendor/ are still someone else's work.
      const changed = p.manifest_path.startsWith(path.join(root, "vendor") + path.sep);
      if (p.source || changed) {
        found.set(`${p.name} ${p.version}`, {
          name: p.name, version: p.version, license: p.license ?? "see text", authors: p.authors,
          url: `https://crates.io/crates/${p.name}/${p.version}`, dir: path.dirname(p.manifest_path), changed: changed && `vendor/${p.name}`,
        });
      }
      // kind null is a normal dependency; "build" and "dev" don't ship.
      for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) todo.push(d.pkg);
    }
  }
  return [...found.values()];
}

/** The npm packages the UI is built from. */
function npmPackages() {
  const lock = JSON.parse(fs.readFileSync(path.join(root, "ui/package-lock.json"), "utf8"));
  return Object.entries(lock.packages)
    .filter(([key, p]) => key && !p.dev && !p.optional)
    .map(([key, p]) => {
      const name = key.replace(/^.*node_modules\//, "");
      return { name, version: p.version, license: p.license ?? "see text", authors: [], url: `https://www.npmjs.com/package/${name}/v/${p.version}`, dir: path.join(root, "ui", key) };
    });
}

/** The fonts in ui/src/exarca-kit/fonts, each with its licence next to it. */
function fonts() {
  const dir = path.join(root, "ui/src/exarca-kit/fonts");
  return [["Anybody", "Anybody", "ofl/anybody"], ["Instrument Sans", "InstrumentSans", "ofl/instrumentsans"]].map(([name, file, at]) => ({
    name, version: "(font)", license: "OFL-1.1", authors: [], changed: "renamed, single weights, digits of equal width", url: `https://github.com/google/fonts/tree/main/${at}`, text: fs.readFileSync(path.join(dir, `${file}-OFL.txt`), "utf8").replace(/\r/g, "").trim(),
  }));
}

const LICENSE_FILE = /^(licen[sc]e|copying|notice|unlicense|copyright)([-_.].*)?$/i;
const SKIP_DIR = /^(tests?|examples?|benches|node_modules|target|\.git)$/i;

/** Licence files in a package, including those of code it carries along. */
function licenseFiles(dir) {
  const files = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true }).sort((a, b) => byName(a.name, b.name))) {
      const full = path.join(d, e.name);
      if (e.isDirectory()) {
        if (/^licen[sc]es?$/i.test(e.name)) {
          for (const f of fs.readdirSync(full).sort()) if (fs.statSync(path.join(full, f)).isFile()) files.push(path.join(full, f));
        } else if (!SKIP_DIR.test(e.name)) walk(full);
      } else if (LICENSE_FILE.test(e.name) && !/\.(rs|js|ts|c|h|cpp|py)$/i.test(e.name)) files.push(full);
    }
  };
  walk(dir);
  return files.map((f) => fs.readFileSync(f, "utf8").replace(/\r/g, "").trim()).filter(Boolean);
}

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;

// Packages published without the text of their own licence, and a package in
// the app that ships that same text.
const SAME_TEXT_AS = { "alloc-stdlib": "alloc-no-stdlib", selectors: "cssparser", "whisper-rs-sys": "memchr" };

// Code by others inside a package, credited only in its source files.
const ALSO = {
  "whisper-rs-sys": [
    `MIT License (parts of ggml, inside whisper.cpp)\n\nCopyright 2024 Mozilla Foundation\nCopyright (c) 2023 Jeffrey Quesnelle and Bowen Peng\n\n${MIT}`,
  ],
};

/** The texts for one package: its own files, or the standard text of its licence. */
function texts(p, all) {
  if (p.text) return [p.text];
  const own = licenseFiles(p.dir);
  const other = SAME_TEXT_AS[p.name];
  if (other) {
    const from = all.find((q) => q.name === other);
    if (!from) throw new Error(`${p.name}: ${other} is no longer in the app, pick another source for its licence text`);
    const wanted = p.name === "whisper-rs-sys" ? /unlicense/i : /./;
    const borrowed = licenseFiles(from.dir).filter((t) => wanted.test(t) && (p.name !== "whisper-rs-sys" || /public domain/i.test(t)));
    if (!borrowed.length) throw new Error(`${p.name}: no licence text found in ${other}`);
    return [...borrowed, ...own];
  }
  if (own.length) return own;
  if (/\bMIT\b/.test(p.license)) {
    // The names its authors gave when publishing it, if any.
    const who = p.authors.map((a) => a.replace(/\s*<.*>/, "")).join(", ") || `the ${p.name} authors`;
    return [`MIT License\n\nCopyright (c) ${who}\n\n${MIT}`];
  }
  throw new Error(`${p.name} ${p.version} (${p.license}) has no licence file; add it to SAME_TEXT_AS in scripts/licenses.mjs`);
}

/** The Rust toolchain's own notice for its standard library, as plain text. */
function rustStd() {
  const file = path.join(run("rustc", ["--print", "sysroot"]).trim(), "share/doc/rust/COPYRIGHT-library.html");
  if (!fs.existsSync(file)) throw new Error(`${file} is missing; install Rust's docs with: rustup component add rust-docs`);
  return fs.readFileSync(file, "utf8")
    .replace(/^[\s\S]*?<body[^>]*>/i, "").replace(/<[^>]*>/g, "")
    .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(+n))
    .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&amp;/g, "&")
    .replace(/[ \t]+$/gm, "").replace(/\n{3,}/g, "\n\n").trim();
}

const all = [...crates(), ...npmPackages(), ...fonts()].sort((a, b) => byName(a.name, b.name) || byName(a.version, b.version));
const INTRO = `THIRD-PARTY SOFTWARE IN EXARCA AGENTS

Exarca Agents contains the open-source software listed here. Each package stays under
its own licence, and the texts follow the list. The source code of every
package, including those under the Mozilla Public License 2.0, can be
downloaded from the address below its name. The app uses it unmodified, except
where the list says "Modified". For the packages with a vendor folder, the
modified source is in that folder of the Exarca Agents source code, and
vendor/README.md says what was changed. The modified fonts are in
ui/src/exarca-kit/fonts there. Where a package offers a choice of licences,
all the texts it ships with are included.

`;
const LIST_START = "PACKAGES\n\n";
const LIST_END = "\n\nLICENCE TEXTS\n";
const list = all.map((p) => `${p.name} ${p.version}\n    ${p.license}\n    ${p.url}${p.changed ? `\n    Modified for Exarca Agents: ${p.changed}` : ""}`).join("\n");

if (process.argv.includes("--check")) {
  const now = fs.existsSync(OUT) ? fs.readFileSync(OUT, "utf8") : "";
  const start = now.indexOf(LIST_START), end = now.indexOf(LIST_END);
  if (start < 0 || !now.startsWith(INTRO) || now.slice(start + LIST_START.length, end) !== list) {
    console.error("src-tauri/THIRD-PARTY-LICENSES.txt is out of date. Run: node scripts/licenses.mjs");
    process.exit(1);
  }
  console.log(`Licence list is up to date (${all.length} packages).`);
} else {
  // Packages that share a text are listed together above one copy of it.
  const groups = new Map();
  for (const p of all) {
    for (const t of new Set([...texts(p, all), ...(ALSO[p.name] ?? [])])) {
      const key = t.replace(/\s+/g, " ");
      if (!groups.has(key)) groups.set(key, { text: t, names: [] });
      const g = groups.get(key);
      if (!g.names.includes(`${p.name} ${p.version}`)) g.names.push(`${p.name} ${p.version}`);
    }
  }
  const line = "=".repeat(78);
  const body = [...groups.values()].map((g) => `${line}\n${g.names.join(", ")}\n${line}\n\n${g.text}\n`).join("\n");
  fs.writeFileSync(OUT, `${INTRO}${LIST_START}${list}${LIST_END}
${body}
${line}
The Rust standard library
${line}

${rustStd()}
`);
  console.log(`Wrote ${path.relative(root, OUT)}: ${all.length} packages, ${groups.size} texts.`);
}
