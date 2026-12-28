// Fails when the Keyboard Shortcuts list (ui/src/shortcuts.json) and the app's
// keys differ: a key in the list that nothing handles, or a key the app
// handles that is in neither the list nor its "leftOut".
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { keyCaps } from "../ui/src/exarca-kit/kit.js";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (f) => fs.readFileSync(path.join(root, f), "utf8");
const caps = (shortcut) => keyCaps(shortcut).join(" ");

const { groups, leftOut } = JSON.parse(read("ui/src/shortcuts.json"));
const listed = new Set(groups.flatMap(([, rows]) => rows.flatMap(([, keys]) => [keys].flat().map(caps))));
const skipped = new Set(Object.keys(leftOut).map(caps));

// The menu bar's keys, whole: MenuItem::with_id(…, Some("Cmd+S")).
const menu = new Set([...read("src-tauri/src/main.rs").matchAll(/MenuItem::with_id\([^;]*?Some\("([^"]+)"\)/g)].map((m) => caps(m[1])));

// The page's keys. Which of ⌃ ⇧ go with them is spread over each handler, so
// only the key itself is compared. The list's own keys don't count.
const page = new Set();
const sources = fs.readdirSync(path.join(root, "ui/src"), { recursive: true }).filter((f) => /\.tsx?$/.test(f) && path.basename(f) !== "Shortcuts.tsx");
for (const f of sources)
  for (const m of read(path.join("ui/src", f)).matchAll(/\be\.key(?:\.toLowerCase\(\))? [!=]== "([^"]+)"/g)) page.add(caps(m[1]));

// Keys the page handles together with ⌘: e.metaKey && e.key === "+".
for (const f of sources)
  for (const m of read(path.join("ui/src", f)).matchAll(/\be\.metaKey && (?:e\.shiftKey && )?e\.key === "([^"]+)"/g)) {
    menu.add(caps(`cmd-${m[1]}`));
    page.delete(caps(m[1]));
  }

const last = (shortcut) => shortcut.split(" ").at(-1);
const problems = [];
for (const s of [...listed, ...skipped]) if (!menu.has(s) && (s.includes("⌘") || !page.has(last(s)))) problems.push(`${s} is in ui/src/shortcuts.json, but nothing in the app handles it`);
for (const s of menu) if (!listed.has(s) && !skipped.has(s)) problems.push(`${s} is in the menu bar, but not in the list or its leftOut`);
const pageListed = new Set([...listed, ...skipped].filter((s) => !s.includes("⌘")).map(last));
for (const k of page) if (!pageListed.has(k)) problems.push(`${k} is handled in the page, but not in the list or its leftOut`);
if (!menu.size || !page.size) problems.push("found no keys in the app's code: has it changed shape?");

for (const p of problems) console.error(p);
process.exit(problems.length ? 1 : 0);
