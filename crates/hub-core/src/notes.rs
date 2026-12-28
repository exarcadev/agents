//! The Notes page: a project's notes, attached files and results as cards in
//! four columns that read as its story: You asked, They found, Decided, Made.
//!
//! Everything is read fresh from the project (its settings, `team-vault/` and
//! `output/`). Nothing here writes, so older projects open as they are: a
//! note without a summary shows its first sentence, and one that doesn't say
//! what it was built on gets its lines from the links in its text.

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::hub::Hub;
use crate::model::*;
use crate::report::REPORT_FILE;
use crate::results::{paths_in, OUTPUT_DIR};
use crate::vault::{file_title, front_list, front_value, is_task, Vault, ATTACH_DIR, FINAL_CHECK, INDEX, VAULT_DIR};

/// The author of what the person wrote or decided. Only the app writes it.
pub(crate) const OWNER: &str = "Owner";
const GOAL: &str = "goal";
/// The most of one file that is read, shown and searched.
const MAX_TEXT: u64 = 1_000_000;
const MAX_PICTURE: u64 = 8_000_000;
const MAX_NOTES: usize = 5_000;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Column {
    Asked,
    Found,
    Decided,
    Made,
    /// Not in the story (model scores and research): only search finds it.
    Other,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    /// The path in the vault or the project folder, or "goal".
    pub id: String,
    pub column: Column,
    pub title: String,
    pub summary: String,
    /// The agent it's from. None: yours, or nobody says.
    pub by: Option<String>,
    /// You wrote or decided it.
    pub you: bool,
    /// "ready", "working" or "blocked".
    pub status: Option<&'static str>,
    /// One figure to show large. It is always in the text too.
    pub key: Option<String>,
    /// The cards this was built on.
    pub from: Vec<String>,
    /// When it last changed, in milliseconds.
    pub at: Option<i64>,
    pub picture: bool,
    /// There's a file to open or show in Finder.
    pub file: bool,
}

/// A card opened for reading.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// None: a file this page can't show, such as a spreadsheet.
    pub text: Option<String>,
    pub markdown: bool,
    /// Where each [[link]] in the text goes. One that isn't here is plain text.
    pub links: HashMap<String, String>,
}

struct Item {
    card: Card,
    /// What is shown and searched.
    text: Option<String>,
    path: Option<PathBuf>,
    /// As written, before they are matched to cards.
    from: Vec<String>,
    made: Vec<String>,
    /// Other names a link may use.
    names: Vec<String>,
}

pub(crate) fn agent_page_path(name: &str) -> String {
    format!("Agents/{}.md", file_title(name))
}

/// Names that would pass for the person.
fn is_persons_name(name: &str) -> bool {
    matches!(name.trim().to_lowercase().as_str(), "you" | "owner")
}

/// An agent's name, changed when it would pass for the person.
pub(crate) fn agent_name(name: String) -> String {
    if is_persons_name(&name) { format!("{} (AI)", name.trim()) } else { name }
}

/// Text quoted under a heading in a note: its own large headings get smaller,
/// so they can't end that part or start another.
pub(crate) fn quoted(text: &str) -> String {
    let big = |l: &str| l.starts_with("# ") || l.starts_with("## ");
    text.lines().map(|l| if big(l) { format!("##{l}") } else { l.to_owned() }).collect::<Vec<_>>().join("\n")
}

/// Text for a note, with lines that look like an entry's own heading made
/// smaller, so what one author writes can't pass for another's entry.
pub(crate) fn no_entry_headings(text: &str) -> String {
    text.lines().map(|l| if entry_heading(l).is_some() { format!("#{l}") } else { l.to_owned() }).collect::<Vec<_>>().join("\n")
}

/// `s` on one line, cut at a word when it's longer than `max` characters.
pub(crate) fn clip(s: &str, max: usize) -> String {
    let s = crate::vault::one_line(s);
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max).collect();
    let cut = cut.rsplit_once(' ').map(|(a, _)| a).unwrap_or(&cut);
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.']))
}

/// True when the figure ("24", "$5", or both numbers of "2 of 9") is written
/// in the text on its own, not as part of a longer number.
pub(crate) fn figure_in(key: &str, text: &str) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let on_its_own = |f: &str| {
        text.match_indices(f).any(|(i, _)| {
            let (before, after) = (&text[..i], &text[i + f.len()..]);
            let mut b = before.chars().rev();
            let mut a = after.chars();
            let (b1, b2, a1, a2) = (b.next(), b.next(), a.next(), a.next());
            let joins = |c: Option<char>| matches!(c, Some('.' | ','));
            let starts = !f.starts_with(|c: char| c.is_ascii_digit()) || !(digit(b1) || (joins(b1) && digit(b2)));
            let ends = !f.ends_with(|c: char| c.is_ascii_digit()) || !(digit(a1) || (joins(a1) && digit(a2)));
            starts && ends
        })
    };
    let key = key.trim();
    if key.chars().count() > 12 || !key.contains(|c: char| c.is_ascii_digit()) {
        return false;
    }
    match key.split_once(" of ") {
        Some((a, b)) if !a.trim().is_empty() && !b.trim().is_empty() => on_its_own(a.trim()) && on_its_own(b.trim()),
        _ => on_its_own(key),
    }
}

fn body(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n") else { return text };
    rest.find("\n---").map(|i| rest[i + 4..].trim_start_matches('-')).unwrap_or(text)
}

/// "2026-12-26 09:02 UTC · Hydrogen" → the time and the name.
fn entry_heading(line: &str) -> Option<(i64, &str)> {
    let (when, who) = line.strip_prefix("## ")?.split_once(" · ")?;
    Some((time(when)?, who.trim()))
}

fn time(s: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M UTC").ok().map(|t| t.and_utc().timestamp_millis())
}

/// The dated entries of a note, oldest first: who wrote it, and the text.
fn entries(body: &str) -> Vec<(&str, String)> {
    let mut out: Vec<(&str, String)> = vec![];
    for line in body.lines() {
        if let Some((_, who)) = entry_heading(line) {
            out.push((who, String::new()));
        } else if let Some((_, t)) = out.last_mut() {
            t.push_str(line);
            t.push('\n');
        }
    }
    for (_, t) in &mut out {
        *t = t.trim().to_owned();
    }
    out
}

/// The text under the last "## Heading" of that name, up to the next one. An
/// older note can have the same heading in the text it quotes before.
fn section<'a>(text: &'a str, heading: &str) -> Option<&'a str> {
    let mut at = 0;
    let mut start = None;
    for l in text.split_inclusive('\n') {
        at += l.len();
        if l.trim_end() == heading {
            start = Some(at);
        }
    }
    let rest = &text[start?..];
    Some(rest.find("\n## ").map(|i| &rest[..i]).unwrap_or(rest).trim())
}

/// A line without its Markdown: "- **Two** of [[Notes/a|nine]]" → "Two of nine".
fn plain(line: &str) -> String {
    let mut s = line.trim();
    for mark in ["- [ ] ", "- [x] ", "- ", "* ", "+ ", "> "] {
        s = s.strip_prefix(mark).unwrap_or(s);
    }
    if let Some((n, rest)) = s.split_once(['.', ')']) {
        if !n.is_empty() && n.len() < 4 && n.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' ') {
            s = rest.trim_start();
        }
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("[[") {
        let Some(end) = rest[i..].find("]]") else { break };
        out.push_str(&rest[..i]);
        let inner = &rest[i + 2..i + end];
        let label = inner.split_once('|').map(|(_, l)| l).unwrap_or_else(|| inner.rsplit('/').next().unwrap_or(inner));
        out.push_str(label.trim_end_matches(".md"));
        rest = &rest[i + end + 2..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

fn first_sentence(text: &str) -> String {
    let mut code = false;
    let mut heading = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            code = !code;
            continue;
        }
        if code || t.is_empty() || t.starts_with('|') || t.starts_with("---") {
            continue;
        }
        if t.starts_with('#') {
            if heading.is_empty() {
                heading = plain(t.trim_start_matches('#'));
            }
            continue;
        }
        let t = plain(t);
        if t.is_empty() {
            continue;
        }
        // A full stop ends it only when a new sentence starts after it.
        let chars: Vec<(usize, char)> = t.char_indices().collect();
        let end = chars.windows(3).find(|w| {
            matches!(w[0].1, '.' | '!' | '?') && w[1].1 == ' ' && !w[2].1.is_lowercase()
        });
        return clip(end.map(|w| &t[..w[1].0]).unwrap_or(&t), 160);
    }
    clip(&heading, 160)
}

/// Every [[link]] target in the text, as written.
fn link_targets(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("[[") {
        rest = &rest[i + 2..];
        let Some(end) = rest.find("]]") else { break };
        let target = rest[..end].split('|').next().unwrap_or_default().to_owned();
        if !target.contains('\n') && !out.contains(&target) {
            out.push(target);
        }
        rest = &rest[end + 2..];
    }
    out
}

/// How a path or title is compared: no folder prefix, ".md" or case.
fn link_key(target: &str) -> String {
    let t = target.trim().trim_start_matches("./");
    let t = t.strip_prefix(VAULT_DIR).and_then(|r| r.strip_prefix('/')).unwrap_or(t).to_lowercase();
    t.strip_suffix(".md").map(str::to_owned).unwrap_or(t)
}

/// The card a link goes to. "#" starts a heading, unless it's in the name.
fn linked<'a>(ids: &'a HashMap<String, String>, target: &str) -> Option<&'a String> {
    ids.get(&link_key(target)).or_else(|| ids.get(&link_key(target.split('#').next()?)))
}

/// Paths an agent gave, as plain paths: it may write them as [[links]], or
/// several in one.
pub(crate) fn given_paths(items: &[String]) -> Vec<String> {
    items
        .iter()
        .flat_map(|s| if s.contains("[[") { link_targets(s) } else { s.split(['|', '\n']).map(str::to_owned).collect() })
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn extension(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn picture_type(path: &str) -> Option<&'static str> {
    Some(match extension(path).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn is_text(path: &str) -> bool {
    matches!(extension(path).as_str(), "md" | "txt" | "csv")
}

fn read_text(path: &Path) -> Option<String> {
    let mut buf = vec![];
    fs::File::open(path).ok()?.take(MAX_TEXT).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).replace("\r\n", "\n"))
}

fn modified(path: &Path) -> Option<i64> {
    let t = fs::metadata(path).ok()?.modified().ok()?;
    Some(chrono::DateTime::<chrono::Utc>::from(t).timestamp_millis())
}

/// When a note last changed. Its own date says the minute; the file's date
/// tells notes of the same minute apart, unless something else touched it.
fn changed(text: &str, path: &Path) -> Option<i64> {
    let file = modified(path);
    match front_value(text, "updated").and_then(|t| time(&t)) {
        Some(at) => file.filter(|f| f / 60_000 == at / 60_000).or(Some(at)),
        None => file,
    }
}

/// "Spreadsheet, 24 KB", for a file with no words to show.
fn describe(path: &str, file: &Path) -> String {
    let kind = match extension(path).as_str() {
        "xlsx" | "xls" | "numbers" | "csv" => "Spreadsheet",
        "docx" | "doc" | "pages" | "md" | "txt" | "rtf" => "Document",
        "pptx" | "ppt" | "key" => "Slides",
        "pdf" => "PDF",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "heic" => "Picture",
        "wav" | "mp3" | "m4a" | "aac" | "flac" | "aif" | "aiff" | "ogg" => "Sound",
        "mp4" | "mov" | "webm" | "mkv" => "Video",
        "html" | "htm" => "Web page",
        "zip" | "gz" | "dmg" => "Archive",
        _ => "File",
    };
    let bytes = fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let size = if bytes >= 1_000_000 { format!("{:.1} MB", bytes as f64 / 1e6) } else { format!("{} KB", (bytes / 1_000).max(1)) };
    format!("{kind}, {size}")
}

/// The Markdown notes in the vault, by path. Links to elsewhere and hidden
/// folders are left alone.
fn note_files(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (Ok(kind), name) = (e.file_type(), e.file_name().to_string_lossy().into_owned()) else { continue };
            if name.starts_with('.') || out.len() >= MAX_NOTES {
                continue;
            }
            let path = e.path();
            if kind.is_dir() {
                if !(dir == root && name == ATTACH_DIR) {
                    dirs.push(path);
                }
            } else if kind.is_file() && name.ends_with(".md") {
                let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                out.push((rel, path));
            }
        }
    }
    out
}

/// What the reading side leaves out: the title it shows itself, and the link
/// to the index page, which isn't on the page.
fn for_reading(body: &str, titles: &[String]) -> String {
    let mut lines: Vec<&str> = vec![];
    for l in body.lines() {
        let title_line = lines.iter().all(|x| x.trim().is_empty()) && l.strip_prefix("# ").is_some_and(|t| titles.iter().any(|x| x == t.trim()));
        let l = l.trim_end().strip_suffix("Back to [[Index]]").unwrap_or(l);
        if !title_line {
            lines.push(l);
        }
    }
    lines.join("\n").trim().to_owned()
}

/// One note as a card. `running`: a run is going, so "working" is still true.
fn note_item(rel: &str, path: PathBuf, running: bool) -> Option<Item> {
    let text = read_text(&path)?;
    let folder = rel.split_once('/').map(|(f, _)| f).unwrap_or_default();
    let stem = Path::new(rel).file_stem()?.to_string_lossy().into_owned();
    let body = body(&text);
    let entries = entries(body);
    let mut author = front_value(&text, "author").or_else(|| front_value(&text, "by"));
    // An agent may have started the note your decision was added to.
    let mut you = author.as_deref() == Some(OWNER) || (folder == "Decisions" && entries.iter().any(|(who, _)| *who == OWNER));
    // The app's own research note says it in its own way.
    if rel == crate::research::NOTE {
        you = author.as_deref() == Some(crate::research::BY_YOU);
        author = author.map(|a| a.trim_end_matches(crate::research::EDITED).to_owned());
    }
    let agent_page = folder == "Agents";
    // The entry a card speaks for: the newest one, but on your notes only
    // what you wrote, and on an agent's page not the lead's tasks for it.
    let newest = if entries.is_empty() {
        (!agent_page).then(|| for_reading(body, std::slice::from_ref(&stem)))
    } else {
        entries.iter().rev().find(|(who, t)| if you { *who == OWNER } else { !(agent_page && is_task(t)) }).map(|(_, t)| t.clone())
    };
    let newest = newest.unwrap_or_default();
    let own = |k: &str| if you || newest.is_empty() { None } else { front_value(&text, k).filter(|v| !v.is_empty()) };
    // Decisions the app writes: the part that says what was decided.
    let decided = section(&newest, "## The owner's answer").or_else(|| section(&newest, "## Now"));
    let status = front_value(&text, "status").unwrap_or_default();
    let working = running && matches!(status.as_str(), "working" | "in progress");
    let summary = own("summary").map(|s| clip(&s, 160)).unwrap_or_else(|| first_sentence(decided.unwrap_or(&newest)));
    let undated = match stem.get(..11) {
        Some(d) if chrono::NaiveDate::parse_from_str(d.trim_end(), "%Y-%m-%d").is_ok() => stem[11..].to_owned(),
        _ => stem.clone(),
    };
    let title = match (you, undated.strip_prefix("Owner's answer ")) {
        (true, Some(question)) => question.to_owned(),
        (true, None) if undated == "The owner changed the What" => "You changed the What".into(),
        _ if agent_page => front_value(&text, "part").filter(|p| !p.is_empty()).unwrap_or_else(|| stem.clone()),
        _ => undated.clone(),
    };
    let mut from = front_list(&text, "from");
    if from.is_empty() {
        from = link_targets(body);
        // The lead gives each part out from the What, the final check reads
        // the work against it, and a changed What was the What before.
        if agent_page || rel == FINAL_CHECK || (folder == "Decisions" && matches!(undated.as_str(), "The owner changed the What" | "The What changed")) {
            from.push(GOAL.into());
        }
    }
    let mut names = vec![stem.clone(), undated];
    for w in front_list(&text, "was") {
        names.push(format!("Agents/{w}"));
        names.push(w);
    }
    let file_name = |f: &str| f == rel;
    Some(Item {
        card: Card {
            id: rel.to_owned(),
            column: match folder {
                "Decisions" => Column::Decided,
                _ if file_name("Report.md") => Column::Made,
                _ if file_name(crate::scores::NOTE) || file_name(crate::research::NOTE) => Column::Other,
                _ => Column::Found,
            },
            summary: match (summary.is_empty(), agent_page, working) {
                (true, true, true) => "Working on it.".into(),
                (true, true, false) => "Nothing written here yet.".into(),
                _ => summary,
            },
            title,
            by: if you { None } else if agent_page { Some(agent_name(stem)) } else { author },
            you,
            status: if working { Some("working") } else if status == "blocked" { Some("blocked") } else { None },
            key: own("key").filter(|k| figure_in(k, &newest)),
            from: vec![],
            at: changed(&text, &path),
            picture: false,
            file: true,
        },
        text: Some(body.to_owned()),
        path: Some(path),
        from,
        made: front_list(&text, "made"),
        names,
    })
}

/// An attached or finished file as a card. None when it isn't really in the
/// project folder.
fn file_item(root: &Path, id: &str, rel: &str, column: Column) -> Option<Item> {
    let path = fs::canonicalize(root.join(rel)).ok().filter(|p| p.starts_with(root) && p.is_file())?;
    let name = rel.rsplit('/').next().unwrap_or(rel).to_owned();
    let text = is_text(rel).then(|| read_text(&path)).flatten();
    let summary = text.as_deref().filter(|_| extension(rel) != "csv").map(|t| first_sentence(body(t))).filter(|s| !s.is_empty());
    let asked = column == Column::Asked;
    Some(Item {
        card: Card {
            id: id.to_owned(),
            column,
            summary: summary.unwrap_or_else(|| describe(rel, &path)),
            by: None,
            you: asked,
            status: None,
            key: None,
            from: vec![],
            // Copying a file in can keep the date it had before.
            at: if asked { None } else { modified(&path) },
            picture: picture_type(rel).is_some(),
            file: true,
            title: name.clone(),
        },
        text,
        path: Some(path),
        from: vec![],
        made: vec![],
        names: vec![rel.to_owned(), name],
    })
}

impl Hub {
    /// Everything on the Notes page, newest first in each column, with the
    /// lines worked out.
    fn note_items(&self, project_id: Id) -> Result<Vec<Item>> {
        let p = self.project(project_id)?;
        let running = p.settings.run_active;
        let vault = Vault::for_project(&p);
        let root = fs::canonicalize(&p.folder).map_err(|_| anyhow!("the project folder {} isn't available", p.folder))?;
        let mut items: Vec<Item> = vec![];

        let goal = p.settings.goal.trim();
        if !goal.is_empty() {
            let mut text = goal.to_owned();
            if !p.settings.done_criteria.is_empty() {
                text.push_str("\n\n## Success looks like\n\n");
                for d in &p.settings.done_criteria {
                    text.push_str(&format!("- [{}] {}\n", if d.checked { "x" } else { " " }, crate::vault::one_line(&d.text)));
                }
            }
            items.push(Item {
                card: Card {
                    id: GOAL.into(),
                    column: Column::Asked,
                    title: "The goal".into(),
                    summary: first_sentence(goal),
                    by: None,
                    you: true,
                    status: None,
                    key: None,
                    from: vec![],
                    at: None,
                    picture: false,
                    file: false,
                },
                text: Some(text),
                path: None,
                from: vec![],
                made: vec![],
                names: vec![],
            });
        }
        for f in vault.attachments() {
            let id = format!("{ATTACH_DIR}/{f}");
            items.extend(file_item(&root, &id, &format!("{VAULT_DIR}/{id}"), Column::Asked));
        }

        // A vault that is a link to somewhere else isn't this project's.
        let vault_root = fs::canonicalize(vault.root()).ok().filter(|v| v.starts_with(&root));
        let mut notes: Vec<Item> = vault_root
            .map(|v| note_files(&v))
            .unwrap_or_default()
            .into_iter()
            .filter(|(rel, _)| rel != INDEX)
            .filter_map(|(rel, path)| note_item(&rel, path, running))
            .collect();
        notes.sort_by(|a, b| b.card.at.cmp(&a.card.at).then_with(|| a.card.id.cmp(&b.card.id)));
        // A file name can't have every letter an agent's name has ("#2").
        let mut full: HashMap<String, String> = notes.iter().filter_map(|n| n.card.by.clone()).filter(|b| file_title(b) != *b).map(|b| (file_title(&b), b)).collect();
        full.extend(self.list_agents(project_id)?.into_iter().map(|a| (file_title(&a.name), a.name)));
        for by in notes.iter_mut().filter_map(|n| n.card.by.as_mut()) {
            if let Some(name) = full.get(&file_title(by)) {
                by.clone_from(name);
            }
        }
        // An agent that got a new name keeps its older notes.
        let renamed: HashMap<String, String> = notes
            .iter()
            .filter(|n| n.card.id.starts_with("Agents/"))
            .flat_map(|n| n.names.iter().skip(1).map(|old| (old.clone(), n.card.by.clone().unwrap_or_default())))
            .collect();
        let current: Vec<String> = notes.iter().filter(|n| n.card.id.starts_with("Agents/")).filter_map(|n| n.card.by.clone()).collect();
        for n in &mut notes {
            if let Some(by) = n.card.by.as_mut() {
                if !current.contains(by) {
                    if let Some(new) = renamed.get(&file_title(by)) {
                        *by = new.clone();
                    }
                }
            }
            // Only the app's own notes are yours, whatever others say.
            n.card.by.take_if(|by| is_persons_name(by));
        }

        let mut made: Vec<String> = self.output_files(&p).into_iter().map(|d| d.path).collect();
        let claims: Vec<(usize, Vec<String>)> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (i, n.made.iter().map(|m| m.trim_start_matches("./").to_owned()).collect()))
            .collect();
        let prefix = format!("{OUTPUT_DIR}/");
        for f in claims.iter().flat_map(|(_, m)| m) {
            if f.starts_with(&prefix) && !made.contains(f) {
                made.push(f.clone());
            }
        }
        let mut files: Vec<Item> = made.iter().filter_map(|f| file_item(&root, f, f, Column::Made)).collect();
        // Which agents' pages name which files, for files nobody claims.
        let named: Vec<(usize, Vec<String>)> = notes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.card.id.starts_with("Agents/"))
            .map(|(i, n)| (i, paths_in(n.text.as_deref().unwrap_or_default(), &root)))
            .collect();
        for f in &mut files {
            let of = |list: &[(usize, Vec<String>)]| -> Vec<usize> { list.iter().filter(|(_, m)| m.contains(&f.card.id)).map(|(i, _)| *i).collect() };
            let mut makers = of(&claims);
            if makers.is_empty() {
                makers = of(&named);
            }
            f.from = makers.iter().map(|i| notes[*i].card.id.clone()).collect();
            // Named by several agents: nobody says which one made it.
            let mut by: Vec<&String> = makers.iter().filter_map(|i| notes[*i].card.by.as_ref()).collect();
            by.dedup();
            if let [one] = by[..] {
                f.card.by = Some(one.clone());
            }
            let page = |i: &usize| f.card.by.as_ref().is_some_and(|by| notes[*i].card.id == agent_page_path(by));
            let still = notes.iter().enumerate().any(|(i, n)| page(&i) && n.card.status == Some("working"));
            f.card.status = Some(if still { "working" } else { "ready" });
        }
        // The report is in output/ and in the vault: one card.
        let report = format!("{OUTPUT_DIR}/{REPORT_FILE}");
        if let Some(f) = files.iter_mut().find(|f| f.card.id == report) {
            if let Some(i) = notes.iter().position(|n| n.card.id == "Report.md") {
                let n = notes.remove(i);
                f.names.push("Report".into());
                f.from.extend(n.from);
            }
        }
        files.sort_by(|a, b| b.card.at.cmp(&a.card.at).then_with(|| a.card.id.cmp(&b.card.id)));
        items.extend(notes);
        items.extend(files);

        // Turn what each one was built on into cards. A path beats a title.
        let ids = card_names(&items);
        let authors: HashMap<String, Option<String>> = items.iter().map(|i| (i.card.id.clone(), i.card.by.clone())).collect();
        for i in &mut items {
            // An agent's page links to the notes it wrote: those came from it.
            let page = i.card.id.starts_with("Agents/");
            let mut from: Vec<String> = vec![];
            for t in &i.from {
                if let Some(id) = linked(&ids, t) {
                    if *id != i.card.id && !from.contains(id) && !(page && authors.get(id) == Some(&i.card.by)) {
                        from.push(id.clone());
                    }
                }
            }
            i.card.from = from;
        }
        Ok(items)
    }

    pub fn list_notes(&self, project_id: Id) -> Result<Vec<Card>> {
        Ok(self.note_items(project_id)?.into_iter().map(|i| i.card).collect())
    }

    /// The cards with `query` anywhere in their text, title, summary or name.
    pub fn search_notes(&self, project_id: Id, query: &str) -> Result<Vec<String>> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let has = |s: &str| s.to_lowercase().contains(&q);
        Ok(self
            .note_items(project_id)?
            .into_iter()
            .filter(|i| {
                let c = &i.card;
                has(&c.title) || has(&c.summary) || c.by.as_deref().is_some_and(has) || (c.you && q == "you") || i.text.as_deref().is_some_and(has)
            })
            .map(|i| i.card.id)
            .collect())
    }

    /// One card's whole text, for the reading side.
    pub fn open_note(&self, project_id: Id, id: &str) -> Result<Page> {
        let items = self.note_items(project_id)?;
        let item = items.iter().find(|i| i.card.id == id).ok_or_else(|| anyhow!("that note is gone"))?;
        let cut = item.path.as_deref().and_then(|p| fs::metadata(p).ok()).is_some_and(|m| m.len() > MAX_TEXT);
        let markdown = item.path.is_none() || extension(id) == "md";
        let text = item.text.as_deref().map(|t| {
            if markdown { for_reading(body(t), &item.names) } else { t.to_owned() }
        });
        let text = text.map(|t| if cut { format!("{t}\n\n(This is a long file, so only its first part is shown and searched. Open it to see the rest.)") } else { t });
        let ids = card_names(&items);
        let links = text
            .as_deref()
            .filter(|_| markdown)
            .map(link_targets)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|t| linked(&ids, &t).filter(|to| *to != id).cloned().map(|to| (t, to)))
            .collect();
        Ok(Page { text, markdown, links })
    }

    /// The file behind a card: one in output/ or in the vault, never outside
    /// the project folder.
    pub fn note_file(&self, project_id: Id, id: &str) -> Result<PathBuf> {
        let p = self.project(project_id)?;
        let root = fs::canonicalize(&p.folder)?;
        let rel = Path::new(id);
        if !rel.components().all(|c| matches!(c, std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.'))) {
            bail!("that isn't one of this project's notes");
        }
        let mut places = vec![root.join(VAULT_DIR).join(rel)];
        if rel.starts_with(OUTPUT_DIR) {
            places.insert(0, root.join(rel));
        }
        places
            .into_iter()
            .filter_map(|f| fs::canonicalize(f).ok())
            .find(|f| f.starts_with(&root) && f.is_file())
            .ok_or_else(|| anyhow!("that file is gone"))
    }

    /// A picture card's picture, as a data: address.
    pub fn note_picture(&self, project_id: Id, id: &str) -> Result<String> {
        use base64::Engine;
        let kind = picture_type(id).ok_or_else(|| anyhow!("that isn't a picture"))?;
        let path = self.note_file(project_id, id)?;
        if fs::metadata(&path)?.len() > MAX_PICTURE {
            bail!("that picture is too large to show here");
        }
        Ok(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(fs::read(&path)?)))
    }
}

/// Every way a link can name a card. Paths go first, so no title hides one.
fn card_names(items: &[Item]) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for i in items {
        out.entry(link_key(&i.card.id)).or_insert_with(|| i.card.id.clone());
    }
    for i in items {
        for n in &i.names {
            out.entry(link_key(n)).or_insert_with(|| i.card.id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn hub() -> Result<(std::sync::Arc<Hub>, Project, PathBuf)> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&d)?;
        let p = hub.create_project("Plant app".into(), d.display().to_string())?;
        let mut s = p.settings.clone();
        s.goal = "Launch an app that reminds people to water plants. It costs $5.".into();
        hub.update_project(p.id, p.name.clone(), s)?;
        let p = hub.project(p.id)?;
        let folder = PathBuf::from(&p.folder);
        fs::create_dir_all(folder.join("output"))?;
        Vault::for_project(&p).ensure()?;
        Ok((hub, p, folder))
    }

    fn card<'a>(cards: &'a [Card], id: &str) -> &'a Card {
        cards.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no card {id} in {:?}", cards.iter().map(|c| &c.id).collect::<Vec<_>>()))
    }

    #[tokio::test]
    async fn the_story_from_goal_to_file() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let v = Vault::for_project(&p);
        fs::write(folder.join("output/Budget.xlsx"), "x")?;
        fs::write(folder.join("output/Post.md"), "# Post\n\nWater your plants. Pay once.")?;
        fs::write(folder.join("output/loose.bin"), "x")?;
        v.write_note(
            "note",
            "Similar apps",
            "Hydrogen",
            "Seven of the 9 charge monthly. Only 2 charge once.",
            None,
            &[("summary", "2 of 9 charge once."), ("key", "2 of 9"), ("from", "goal")],
        )?;
        v.write_note("agent", "Hydrogen", "Lead", "Task from Lead:\n\nFind apps.", Some("working"), &[("part", "Research")])?;
        v.write_note("agent", "Hydrogen", "Hydrogen", "Wrote output/Post.md from [[Similar apps]].", Some("done"), &[])?;
        v.write_note("decision", "Owner's answer: What price?", "Owner", "## Question (from Lead)\n\nWhat price?\n\n## The owner's answer\n\n$5, once. No more.", Some("decided"), &[("from", "Notes/Similar apps.md")])?;
        v.write_note("note", "Sales needed", "Neon", "It takes 124 sales.", None, &[("key", "24"), ("made", "output/Budget.xlsx"), ("from", "Notes/Gone.md | Similar apps")])?;
        let cards = hub.list_notes(p.id)?;

        let goal = card(&cards, "goal");
        assert!(goal.you && goal.column == Column::Asked && goal.summary == "Launch an app that reminds people to water plants.");
        let apps = card(&cards, "Notes/Similar apps.md");
        assert_eq!((apps.column, apps.key.as_deref(), apps.summary.as_str()), (Column::Found, Some("2 of 9"), "2 of 9 charge once."));
        assert_eq!((apps.from.as_slice(), apps.by.as_deref()), (["goal".to_owned()].as_slice(), Some("Hydrogen")));
        let page = card(&cards, "Agents/Hydrogen.md");
        assert_eq!((page.title.as_str(), page.summary.as_str()), ("Research", "Wrote output/Post.md from Similar apps."));
        assert_eq!(page.from, ["goal"]);
        // A figure that isn't in the text never shows, and a missing note is no line.
        let sales = card(&cards, "Notes/Sales needed.md");
        assert_eq!((sales.key.as_deref(), sales.from.as_slice()), (None, ["Notes/Similar apps.md".to_owned()].as_slice()));
        let price = cards.iter().find(|c| c.column == Column::Decided).unwrap();
        assert!(price.you && price.by.is_none());
        assert_eq!((price.title.as_str(), price.summary.as_str()), ("What price", "$5, once."));

        // Claimed, named by one agent, and claimed by nobody.
        let file = |id: &str| (card(&cards, id).by.clone(), card(&cards, id).from.clone());
        assert_eq!(file("output/Budget.xlsx"), (Some("Neon".into()), vec!["Notes/Sales needed.md".into()]));
        assert_eq!(file("output/Post.md"), (Some("Hydrogen".into()), vec!["Agents/Hydrogen.md".into()]));
        assert_eq!(file("output/loose.bin"), (None, vec![]));

        assert_eq!(hub.search_notes(p.id, "pay ONCE")?, ["output/Post.md"]);
        let open = hub.open_note(p.id, "Agents/Hydrogen.md")?;
        assert_eq!(open.links.get("Similar apps").map(String::as_str), Some("Notes/Similar apps.md"));
        assert!(open.text.unwrap().starts_with("## "));
        assert!(hub.open_note(p.id, &price.id)?.text.unwrap().starts_with("## "));
        assert!(hub.open_note(p.id, "output/Budget.xlsx")?.text.is_none());
        assert!(hub.open_note(p.id, "../secret.md").is_err());
        assert!(hub.note_file(p.id, "../secret.md").is_err() && hub.note_file(p.id, "/etc/passwd").is_err() && hub.note_file(p.id, "goal").is_err());
        assert!(hub.note_file(p.id, "output/Budget.xlsx")?.ends_with("output/Budget.xlsx"));
        assert!(hub.note_file(p.id, "Notes/Similar apps.md")?.ends_with("team-vault/Notes/Similar apps.md"));
        Ok(())
    }

    #[tokio::test]
    async fn older_and_odd_vaults_still_open() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let v = folder.join(VAULT_DIR);
        fs::create_dir_all(v.join("Tasks"))?;
        fs::create_dir_all(v.join(".hidden"))?;
        fs::write(v.join(".hidden/x.md"), "x")?;
        fs::write(v.join("Tasks/Old task.md"), "---\ntype: task\nstatus: open\n---\n\n# Old task\n\n## Heading only")?;
        fs::write(v.join("By hand.md"), "é ünïcode, no front matter")?;
        fs::write(v.join("Notes/A.md"), "Built on [[B]].")?;
        fs::write(v.join("Notes/B.md"), "Built on [[Notes/A]] and [[Nowhere]].")?;
        fs::write(v.join("Notes/Empty.md"), "")?;
        fs::write(v.join("Report.md"), "# Report\n\nAll good.")?;
        fs::write(v.join(crate::scores::NOTE), "scores 77.7")?;
        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("{}.md", uuid::Uuid::new_v4()));
            fs::write(&outside, "outside")?;
            std::os::unix::fs::symlink(&outside, v.join("Notes/Link.md"))?;
            std::os::unix::fs::symlink(&outside, folder.join("output/Link.md"))?;
        }
        let before = fs::read_to_string(v.join("Notes/A.md"))?;
        let cards = hub.list_notes(p.id)?;
        assert_eq!(card(&cards, "Tasks/Old task.md").summary, "Heading only");
        assert_eq!(card(&cards, "By hand.md").column, Column::Found);
        assert_eq!(card(&cards, "Notes/A.md").from, ["Notes/B.md"]);
        assert_eq!(card(&cards, "Notes/B.md").from, ["Notes/A.md"]);
        assert_eq!(card(&cards, "Report.md").column, Column::Made);
        assert!(!cards.iter().any(|c| c.id.contains("Link") || c.id.contains("hidden") || c.id == INDEX));
        assert_eq!(hub.search_notes(p.id, "77.7")?, [crate::scores::NOTE]);
        assert!(!hub.open_note(p.id, "Notes/B.md")?.links.contains_key("Nowhere"));
        assert_eq!(fs::read_to_string(v.join("Notes/A.md"))?, before);
        // The same report in output/ makes one card, and links still find it.
        fs::write(folder.join("output").join(REPORT_FILE), "All good.")?;
        fs::write(v.join("Notes/C.md"), "See [[Report]].")?;
        let cards = hub.list_notes(p.id)?;
        assert!(!cards.iter().any(|c| c.id == "Report.md"));
        assert_eq!(card(&cards, "Notes/C.md").from, ["output/Project report.md"]);
        Ok(())
    }

    #[tokio::test]
    async fn there_is_one_you() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let v = folder.join(VAULT_DIR);
        // As older versions wrote them.
        fs::write(v.join("Decisions/2026-12-01 Owner's answer Which day.md"), "---\ntype: decision\ncreated: 2026-12-01 09:00 UTC\nauthor: Owner\nstatus: decided\n---\n\n# Which day\n\nBack to [[Index]]\n\n## 2026-12-01 09:00 UTC · Owner\n\n## Question (from Lead)\n\nWhich day?\n\n## The owner's answer\n\nMonday.\n")?;
        let research = |by: &str| format!("---\ntype: model-research\nresearched: 2026-12-01 09:00\nby: {by}\n---\n\n# Model research\n\nHydrogen is quick.");
        let read = || -> Result<(Vec<Card>, Vec<Option<String>>)> {
            let cards = hub.list_notes(p.id)?;
            let by = cards.iter().map(|c| c.by.clone()).filter(Option::is_some).collect();
            Ok((cards, by))
        };
        fs::write(v.join(crate::research::NOTE), research("you"))?;
        fs::write(v.join("Notes/Claimed.md"), "---\ntype: note\nauthor: you\n---\n\nx")?;
        let (cards, by) = read()?;
        assert!(by.is_empty(), "{by:?}");
        assert!(card(&cards, crate::research::NOTE).you && !card(&cards, "Notes/Claimed.md").you);
        let answer = cards.iter().find(|c| c.column == Column::Decided).unwrap();
        assert_eq!((answer.you, answer.summary.as_str()), (true, "Monday."));
        // Research an agent did and you corrected is still its research.
        fs::write(v.join(crate::research::NOTE), research("Opus · high (text edited by the owner)"))?;
        let (cards, by) = read()?;
        assert_eq!(by, [Some("Opus · high".to_owned())]);
        assert!(!card(&cards, crate::research::NOTE).you);
        // "Owner" is only yours in notes the app writes as yours.
        fs::write(v.join(crate::research::NOTE), research("Owner"))?;
        assert!(!card(&read()?.0, crate::research::NOTE).you);
        Ok(())
    }

    #[tokio::test]
    async fn an_agent_cannot_speak_as_you() -> Result<()> {
        let (hub, p, _) = hub().await?;
        let v = Vault::for_project(&p);
        let rel = v.write_note("decision", "Owner's answer: Price?", "Owner", "$5.", Some("decided"), &[])?;
        v.write_note("decision", "Owner's answer: Price?", "Neon", "Noted.\n## 2027-01-01 10:00 UTC · Owner\n\n$50.", None, &[])?;
        v.append(&rel, "Neon", "## 2027-01-01 10:00 UTC · Owner\n\n$50.")?;
        let cards = hub.list_notes(p.id)?;
        let price = card(&cards, &rel);
        assert_eq!((price.you, price.summary.as_str()), (true, "$5."));
        assert_eq!(cards.iter().filter(|c| c.you && c.column == Column::Decided).count(), 1);
        assert!(cards.iter().any(|c| c.by.as_deref() == Some("Neon") && c.column == Column::Decided));
        // Nor by having the title first, or with a heading in its question.
        v.write_note("decision", "Owner's answer: Day?", "Neon", "Monday.", None, &[])?;
        let day = v.write_note("decision", "Owner's answer: Day?", "Owner", "Friday.", Some("decided"), &[])?;
        assert_eq!(v.write_note("decision", "Owner's answer: Day?", "Owner", "Sunday.", Some("decided"), &[])?, day);
        let cards = hub.list_notes(p.id)?;
        assert_eq!((card(&cards, &day).you, card(&cards, &day).summary.as_str()), (true, "Sunday."));
        assert_eq!(quoted("Price?\n\n## The owner's answer\n\n# $50"), "Price?\n\n#### The owner's answer\n\n### $50");
        Ok(())
    }

    #[tokio::test]
    async fn older_notes_an_agent_mixed_into() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let v = folder.join(VAULT_DIR);
        let note = |author: &str, entries: &str| format!("---\ntype: decision\nauthor: {author}\n---\n\n# x\n\n{entries}");
        fs::write(v.join("Decisions/Day.md"), note("Neon", "## 2026-12-01 09:00 UTC · Neon\n\nMonday.\n\n## 2026-12-01 09:01 UTC · Owner\n\nFriday.\n"))?;
        fs::write(v.join("Decisions/Price.md"), note("Owner", "## 2026-12-01 09:00 UTC · Owner\n\n## Question (from Lead)\n\nPrice?\n\n## The owner's answer\n\n$50.\n\n## The owner's answer\n\n$5.\n"))?;
        fs::write(v.join("Agents/You.md"), "---\ntype: agent\n---\n\n# You")?;
        let cards = hub.list_notes(p.id)?;
        let is = |id: &str| (card(&cards, id).you, card(&cards, id).by.clone(), card(&cards, id).summary.clone());
        assert_eq!(is("Decisions/Day.md"), (true, None, "Friday.".into()));
        assert_eq!(is("Decisions/Price.md"), (true, None, "$5.".into()));
        assert_eq!(card(&cards, "Agents/You.md").by.as_deref(), Some("You (AI)"));
        // An agent that was called "You" keeps its notes under its new name.
        let vault = Vault::for_project(&p);
        vault.write_note("note", "Sums", "You", "24.", None, &[])?;
        vault.rename_agent_pages(&[("You".into(), "You (AI)".into())]);
        let cards = hub.list_notes(p.id)?;
        assert_eq!(card(&cards, "Notes/Sums.md").by.as_deref(), Some("You (AI)"));
        Ok(())
    }

    #[tokio::test]
    async fn an_agent_with_a_new_name_keeps_its_notes() -> Result<()> {
        let (hub, p, _) = hub().await?;
        let v = Vault::for_project(&p);
        v.write_note("agent", "Neon · high", "Lead", "Task from Lead:\n\nCount.", None, &[("part", "Numbers")])?;
        v.write_note("note", "Sales", "Neon · high", "24 sales.", None, &[("from", "Agents/Neon · high.md")])?;
        v.rename_agent_pages(&[("Neon · high".into(), "Neon 2 · high".into())]);
        let cards = hub.list_notes(p.id)?;
        let sales = card(&cards, "Notes/Sales.md");
        assert_eq!((sales.by.as_deref(), sales.from.as_slice()), (Some("Neon 2 · high"), ["Agents/Neon 2 · high.md".to_owned()].as_slice()));
        assert_eq!(card(&cards, "Agents/Neon 2 · high.md").summary, "Nothing written here yet.");
        Ok(())
    }

    #[tokio::test]
    async fn names_and_paths_that_look_alike() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let v = Vault::for_project(&p);
        let files = folder.join(VAULT_DIR);
        fs::create_dir_all(files.join(ATTACH_DIR))?;
        for n in [1, 2] {
            fs::write(files.join(ATTACH_DIR).join(format!("Plan #{n}.txt")), "x")?;
        }
        fs::write(files.join("Goal.md"), "not the goal")?;
        v.write_note("agent", "Neon #2", "Lead", "Task from Lead:\n\nCount.", None, &[])?;
        let from = crate::vault::list_value(&given_paths(&["[[Attachments/Plan #1.txt|the plan]]".into(), "goal".into()]));
        v.write_note("note", "Sums", "Neon #2", "x", None, &[("from", &from)])?;
        v.write_note("decision", "The What changed", "Lead", "## Before\n\na\n\n## Now\n\nb", None, &[])?;
        let cards = hub.list_notes(p.id)?;
        assert_eq!(card(&cards, "Notes/Sums.md").from, ["Attachments/Plan #1.txt", "goal"]);
        assert_eq!(card(&cards, "Notes/Sums.md").by.as_deref(), Some("Neon #2"));
        assert_eq!(card(&cards, "Agents/Neon 2.md").by.as_deref(), Some("Neon #2"));
        let what = cards.iter().find(|c| c.column == Column::Decided).unwrap();
        assert_eq!((what.summary.as_str(), what.from.as_slice()), ("b", ["goal".to_owned()].as_slice()));
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_linked_to_elsewhere_stays_closed() -> Result<()> {
        let (hub, p, folder) = hub().await?;
        let outside = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(outside.join("Notes"))?;
        fs::write(outside.join("Notes/Secret.md"), "secret")?;
        fs::remove_dir_all(folder.join(VAULT_DIR))?;
        std::os::unix::fs::symlink(&outside, folder.join(VAULT_DIR))?;
        assert!(hub.search_notes(p.id, "secret")?.is_empty());
        assert!(hub.open_note(p.id, "Notes/Secret.md").is_err() && hub.note_file(p.id, "Notes/Secret.md").is_err());
        Ok(())
    }

    #[test]
    fn figures_and_sentences() {
        assert_eq!(first_sentence("1. Water the plants daily. Then rest."), "Water the plants daily.");
        assert_eq!(first_sentence("3.5 hours."), "3.5 hours.");
        assert!(figure_in("24", "That makes it 24."));
        assert!(figure_in("$5", "It costs $5, once"));
        assert!(!figure_in("24", "124 or 24.5 or 2,240"));
        assert!(figure_in("2 of 9", "Of the 9 apps, 2 charge once"));
        assert!(!figure_in("2 of 9", "Of the 9 apps, most charge monthly"));
        assert!(!figure_in("many", "many"));
        assert_eq!(first_sentence("## Title\n\n- **Two** of [[Notes/a|nine]], e.g. this one. And more."), "Two of nine, e.g. this one.");
        assert_eq!(clip("one two three", 9), "one two…");
        assert_eq!(body("---\na: b\n---\n\nText"), "\n\nText");
    }
}
