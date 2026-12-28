//! The project's shared vault: a plain Markdown folder (`team-vault/` in the
//! project folder) that every agent on the project reads and writes, so work
//! survives handoffs without relying on summaries. The app's Notes page (see
//! notes.rs) shows it as the project's story.
//!
//! Layout:
//! - `Index.md`: short and read first. Goal, done criteria, rules, the team,
//!   and links to every page. The hub rewrites it; agents don't.
//! - `Agents/<name>.md`: one page per agent: its part, its model and why the
//!   lead picked it, and a running log of what it found and made.
//! - `Decisions/<date> <title>.md`: one note per decision, with the options,
//!   who decided and why.
//! - `Notes/<title>.md`: anything else worth keeping (research, sources).
//!
//! A note's front matter may also say, for the Notes page: `summary` (one
//! sentence), `key` (one figure), `from` (the notes it was built on) and
//! `made` (files in output/). Older notes have none of these.

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::model::*;
use crate::notes::OWNER;
use crate::providers;

pub const VAULT_DIR: &str = "team-vault";
pub const INDEX: &str = "Index.md";
const KINDS: [(&str, &str); 3] = [("agent", "Agents"), ("decision", "Decisions"), ("note", "Notes")];

fn back_links() -> String {
    "Back to [[Index]]".into()
}

/// Most entries per section in the index, so it stays short.
const INDEX_LIMIT: usize = 25;

pub struct Vault {
    root: PathBuf,
}

/// A note's path inside the vault and its title, for listings.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteInfo {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub status: Option<String>,
    pub owner: Option<String>,
    pub author: Option<String>,
    /// For an agent's page: the part of the work it does.
    pub part: Option<String>,
}

/// A file name macOS and Windows all accept, kept readable.
pub fn file_title(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']') { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().filter(|w| !w.chars().all(|c| c == '.')).collect();
    let mut out = String::new();
    for w in words {
        if out.chars().count() + w.chars().count() > 70 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    let out = out.trim_start_matches('.').trim().to_owned();
    if out.is_empty() { "Untitled".into() } else { out }
}

fn now() -> String {
    Utc::now().format("%Y-%m-%d %H:%M UTC").to_string()
}

/// Reads `key: value` from a note's front matter.
pub(crate) fn front_value(text: &str, key: &str) -> Option<String> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    rest[..end].lines().find_map(|l| l.strip_prefix(&format!("{key}: ")).map(|v| v.trim().to_owned()))
}

/// Sets `key: value` in a note's front matter, adding the key if it's missing.
fn set_front_value(text: &str, key: &str, value: &str) -> String {
    let Some(rest) = text.strip_prefix("---\n") else { return text.to_owned() };
    let Some(end) = rest.find("\n---") else { return text.to_owned() };
    let mut lines: Vec<String> = rest[..end].lines().map(str::to_owned).collect();
    let line = format!("{key}: {value}");
    match lines.iter_mut().find(|l| l.starts_with(&format!("{key}: "))) {
        Some(l) => *l = line,
        None => lines.push(line),
    }
    format!("---\n{}{}", lines.join("\n"), &rest[end..])
}

/// Between the values of a front matter field that holds several.
pub(crate) const LIST_SEPARATOR: &str = " | ";
/// Fields that hold several values: a later entry adds to them.
const LIST_FIELDS: [&str; 2] = ["from", "made"];

/// The values of a field that holds several.
pub(crate) fn front_list(text: &str, key: &str) -> Vec<String> {
    let v = front_value(text, key).unwrap_or_default();
    v.split(LIST_SEPARATOR.trim()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// Several values as one front matter line.
pub(crate) fn list_value(items: &[String]) -> String {
    let mut out: Vec<String> = vec![];
    for i in items {
        let i = one_line(i);
        if !i.is_empty() && !i.contains('|') && !out.contains(&i) {
            out.push(i);
        }
    }
    out.join(LIST_SEPARATOR)
}

/// Takes `key` out of a note's front matter.
fn drop_front_value(text: &str, key: &str) -> String {
    let Some(rest) = text.strip_prefix("---\n") else { return text.to_owned() };
    let Some(end) = rest.find("\n---") else { return text.to_owned() };
    let lines: Vec<&str> = rest[..end].lines().filter(|l| !l.starts_with(&format!("{key}: "))).collect();
    format!("---\n{}{}", lines.join("\n"), &rest[end..])
}

/// The two ways the lead's entry on an agent's page starts (see `agent_page`).
pub(crate) fn is_task(entry: &str) -> bool {
    entry.starts_with("Task from ") || entry.starts_with("**Why this model:**")
}

pub(crate) fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Vault {
    pub fn for_project(p: &Project) -> Self {
        Self { root: Path::new(&p.folder).join(VAULT_DIR) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create the folders. Does nothing if the project folder is gone.
    pub fn ensure(&self) -> Result<()> {
        let parent = self.root.parent().ok_or_else(|| anyhow!("bad project folder"))?;
        if !parent.is_dir() {
            bail!("the project folder {} doesn't exist", parent.display());
        }
        for (_, dir) in KINDS {
            fs::create_dir_all(self.root.join(dir))?;
        }
        Ok(())
    }

    /// Resolve a path an agent gave, refusing anything outside the vault or
    /// that isn't a Markdown note.
    fn resolve(&self, rel: &str) -> Result<PathBuf> {
        let rel = rel.trim().trim_start_matches(&format!("{VAULT_DIR}/")).trim_start_matches("./");
        let rel = rel.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")).unwrap_or(rel);
        let mut rel = rel.to_owned();
        if !rel.ends_with(".md") {
            rel.push_str(".md");
        }
        let p = Path::new(&rel);
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            bail!("give a path inside the vault, like Tasks/Build the page.md");
        }
        Ok(self.root.join(p))
    }

    pub fn read(&self, rel: &str) -> Result<String> {
        let path = self.resolve(rel)?;
        fs::read_to_string(&path).map_err(|_| anyhow!("no note at {rel}; call read_vault with no path to see them all"))
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.root).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    /// Every note except the index, newest first within each kind.
    pub fn list(&self) -> Vec<NoteInfo> {
        let mut out = vec![];
        for (kind, dir) in KINDS {
            let Ok(entries) = fs::read_dir(self.root.join(dir)) else { continue };
            let mut notes: Vec<(std::time::SystemTime, NoteInfo)> = entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
                .map(|e| {
                    let path = e.path();
                    let text = fs::read_to_string(&path).unwrap_or_default();
                    let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    (
                        modified,
                        NoteInfo {
                            path: self.rel(&path),
                            kind: kind.into(),
                            title,
                            status: front_value(&text, "status"),
                            owner: front_value(&text, "owner"),
                            author: front_value(&text, "author"),
                            part: front_value(&text, "part"),
                        },
                    )
                })
                .collect();
            notes.sort_by(|a, b| b.0.cmp(&a.0));
            out.extend(notes.into_iter().map(|(_, n)| n));
        }
        out
    }

    /// Create a note, or add to it if it already exists. Returns its path.
    /// `status` sets the note's status (e.g. open, in progress, done).
    /// `fields` are extra front matter. A new entry replaces them, except the
    /// lists, which it adds to. A summary or figure it doesn't give goes, as
    /// the old one no longer says what the newest entry does.
    pub fn write_note(&self, kind: &str, title: &str, author: &str, text: &str, status: Option<&str>, fields: &[(&str, &str)]) -> Result<String> {
        self.ensure()?;
        let dir = KINDS
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, d)| *d)
            .ok_or_else(|| anyhow!("kind must be agent, decision or note"))?;
        // Agents sometimes pass "Tasks/Build the track" as the title; the
        // folder already says what it is.
        let t = title.trim();
        let t = ["Agents/", "Agents ", "Decisions/", "Decisions ", "Notes/", "Notes "]
            .iter()
            .find_map(|p| t.strip_prefix(p))
            .unwrap_or(t);
        let title = file_title(t);
        let name = if kind == "decision" && !title.starts_with(|c: char| c.is_ascii_digit()) {
            format!("{} {title}", Utc::now().format("%Y-%m-%d"))
        } else {
            title.clone()
        };
        // One note per title: an existing note with the same title (ignoring
        // case, a "Tasks " style prefix or a date) gets the entry instead of
        // a second file, so a reopened task keeps its history in one place.
        // Your decisions and the agents' never share one: the next number then.
        let yours = |p: &Path| fs::read_to_string(p).ok().and_then(|t| front_value(&t, "author")).as_deref() == Some(OWNER);
        let mut n = 1;
        let path = loop {
            let name = if n == 1 { name.clone() } else { format!("{name} ({n})") };
            match self.same_note(dir, &name) {
                Some(p) if kind == "decision" && yours(&p) != (author == OWNER) => n += 1,
                found => break found.unwrap_or_else(|| self.root.join(dir).join(format!("{name}.md"))),
            }
        };
        let entry = format!("\n## {} · {author}\n\n{}\n", now(), crate::notes::no_entry_headings(text.trim()));
        let mut body = match fs::read_to_string(&path) {
            Ok(mut existing) => {
                if !is_task(text.trim()) {
                    for k in ["summary", "key"] {
                        existing = drop_front_value(&existing, k);
                    }
                }
                existing + &entry
            }
            Err(_) => {
                let status = status.unwrap_or(if kind == "note" { "" } else { "open" });
                let mut fm = format!("---\ntype: {kind}\ncreated: {}\nauthor: {author}\n", now());
                if !status.is_empty() {
                    fm.push_str(&format!("status: {status}\n"));
                }
                format!("{fm}---\n\n# {title}\n\n{}\n{entry}", back_links())
            }
        };
        for (k, v) in fields.iter().filter(|(_, v)| !v.is_empty()) {
            if LIST_FIELDS.contains(k) {
                let mut all = front_list(&body, k);
                all.extend(v.split(LIST_SEPARATOR.trim()).map(str::to_owned));
                body = set_front_value(&body, k, &list_value(&all));
            } else {
                body = set_front_value(&body, k, &one_line(v));
            }
        }
        if let Some(s) = status {
            body = set_front_value(&body, "status", &one_line(s));
        }
        body = set_front_value(&body, "updated", &now());
        fs::write(&path, body)?;
        Ok(self.rel(&path))
    }

    /// An agent's page, written when the lead gives it a part: the part, the
    /// model, why it was picked and the task. A later task for the same agent
    /// is added to its page.
    pub fn agent_page(&self, lead: &str, agent: &Agent, task: &str) -> Result<String> {
        let part = agent.config.part.clone().unwrap_or_default();
        let model = [providers::model_label(&agent.config.provider, agent.config.model.as_deref()), agent.config.effort.clone().unwrap_or_default()]
            .iter()
            .filter(|x| !x.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        let why = agent.config.why.clone().unwrap_or_default();
        let mut text = format!("Task from {lead}:\n\n{}", task.trim());
        let known = self.same_note("Agents", &file_title(&agent.name)).and_then(|p| fs::read_to_string(p).ok());
        if !why.is_empty() && !known.is_some_and(|t| t.contains(&why)) {
            text = format!("**Why this model:** {why}\n\n{text}");
        }
        let rel = self.write_note("agent", &agent.name, lead, &text, Some("working"), &[("part", &one_line(&part)), ("model", &model)])?;
        // The page may be older than the part or the model it now has.
        for (key, value) in [("status", "working"), ("part", &one_line(&part)), ("model", &model)] {
            if !value.is_empty() {
                self.set_field(&rel, key, value)?;
            }
        }
        Ok(rel)
    }

    /// Agents got new names (another model or effort): their pages follow,
    /// unless there already is one by that name. `names` holds (old, new).
    /// All pages step aside first, so two agents can swap names.
    pub fn rename_agent_pages(&self, names: &[(String, String)]) {
        let dir = self.root.join("Agents");
        let page = |name: &str| dir.join(format!("{name}.md"));
        let mut moving = vec![];
        for (old, new) in names {
            let (old, new) = (file_title(old), file_title(new));
            let aside = page(&format!("{old} (being renamed)"));
            if old != new && page(&old).is_file() && !aside.exists() && fs::rename(page(&old), &aside).is_ok() {
                moving.push((old, new, aside));
            }
        }
        // A page whose new name is taken goes back, which can take another's.
        while let Some(i) = moving.iter().position(|(_, new, _)| page(new).exists()) {
            let (old, _, aside) = moving.remove(i);
            let _ = fs::rename(aside, page(&old));
        }
        for (old, new, aside) in moving {
            let to = page(&new);
            if !to.exists() && fs::rename(&aside, &to).is_ok() {
                if let Ok(text) = fs::read_to_string(&to) {
                    // Links from other notes still use the old name.
                    let mut was = front_list(&text, "was");
                    was.push(old.clone());
                    let text = set_front_value(&text, "was", &list_value(&was));
                    let _ = fs::write(&to, text.replacen(&format!("\n# {old}\n"), &format!("\n# {new}\n"), 1));
                }
            }
        }
    }

    /// The existing note in `dir` that has the same title as `name`, if any.
    fn same_note(&self, dir: &str, name: &str) -> Option<PathBuf> {
        let key = |s: &str| -> String {
            let s = s.trim().to_lowercase();
            let s = ["tasks ", "decisions ", "notes ", "task "].iter().find_map(|p| s.strip_prefix(p)).map(str::to_owned).unwrap_or(s);
            // "2026-12-14 Title" → "title"
            let s = if s.len() > 11 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' && s.as_bytes()[10] == b' ' { s[11..].to_owned() } else { s };
            let s = ["tasks ", "decisions ", "notes "].iter().find_map(|p| s.strip_prefix(p)).map(str::to_owned).unwrap_or(s);
            s.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let want = key(name);
        fs::read_dir(self.root.join(dir))
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "md") && p.file_stem().is_some_and(|s| key(&s.to_string_lossy()) == want))
    }

    /// Change one front matter value of an existing note.
    pub fn set_field(&self, rel: &str, key: &str, value: &str) -> Result<()> {
        let path = self.resolve(rel)?;
        let text = fs::read_to_string(&path).map_err(|_| anyhow!("no note at {rel}"))?;
        fs::write(&path, set_front_value(&text, key, value))?;
        Ok(())
    }

    /// Add a dated entry to an existing note.
    pub fn append(&self, rel: &str, author: &str, text: &str) -> Result<()> {
        let path = self.resolve(rel)?;
        let mut body = fs::read_to_string(&path).map_err(|_| anyhow!("no note at {rel}"))?;
        body.push_str(&format!("\n## {} · {author}\n\n{}\n", now(), crate::notes::no_entry_headings(text.trim())));
        fs::write(&path, set_front_value(&body, "updated", &now()))?;
        Ok(())
    }

    /// Rewrite `Index.md`: the short page every agent reads first.
    pub fn write_index(&self, p: &Project, team: &[Agent]) -> Result<()> {
        self.ensure()?;
        let s = &p.settings;
        let mut out = format!(
            "---\ntype: index\nupdated: {}\n---\n\n# {} · team vault\n\n\
             Read this first. It is short on purpose: open the linked notes for the details, \
             and work from those source notes rather than from summaries in messages. \
             The hub keeps this page up to date; record your own work on your agent page and in decision and other notes.\n\n## The What\n\n{}\n",
            now(),
            p.name,
            if s.goal.trim().is_empty() { "Not set yet." } else { s.goal.trim() }
        );
        let files = self.attachments();
        if !files.is_empty() {
            out.push_str("\n## Attached to the What\n\nFiles the owner attached. Open them; images can be viewed with your file-reading tool.\n\n");
            for f in &files {
                out.push_str(&format!("- [[{ATTACH_DIR}/{f}]] ({VAULT_DIR}/{ATTACH_DIR}/{f})\n"));
            }
        }
        if self.root.join("Report.md").exists() {
            out.push_str("\n## Project report\n\n[[Report]]: the whole project in one page (also saved as output/Project report.md).\n");
        }
        if !s.done_criteria.is_empty() {
            out.push_str("\n## Success looks like\n\n");
            for d in &s.done_criteria {
                out.push_str(&format!("- [{}] {}\n", if d.checked { "x" } else { " " }, d.text));
            }
        }
        let rules = s.rules.lines(&s.allowed());
        if !rules.is_empty() {
            out.push_str("\n## Team rules\n\n");
            for r in rules {
                out.push_str(&format!("- {r}\n"));
            }
        }
        if self.root.join(crate::scores::NOTE).exists() {
            out.push_str(
                "\n## Model scores\n\n[[Model scores]]: current benchmark scores for the models the owner can use, updated daily. \
                 Read it before you split the work or pick a model, and give a reason for each pick.\n",
            );
        }
        if self.root.join(crate::research::NOTE).exists() {
            out.push_str("\n## Model research\n\n[[Model research]]: which model is best at which kind of work, researched on the web by a lead.\n");
        }
        if self.root.join(FINAL_CHECK).exists() {
            out.push_str("\n## Final check\n\n[[Final check]]: issues the final check flagged in the finished work.\n");
        }
        let notes = self.list();
        if !team.is_empty() {
            out.push_str("\n## Team\n\nThe lead splits the work; each agent does one part and reports only to the lead.\n\n");
            for a in team {
                let page = notes.iter().find(|n| n.kind == "agent" && n.title == file_title(&a.name));
                let name = match page {
                    Some(n) => format!("[[{}|{}]]", n.path.trim_end_matches(".md"), a.name),
                    None => format!("**{}**", a.name),
                };
                let what = match (&a.config.part, a.config.role.id.as_str()) {
                    (_, crate::roles::LEAD) => "lead".to_owned(),
                    (Some(part), _) => one_line(part),
                    (None, _) => a.config.role.name.clone(),
                };
                out.push_str(&format!("- {name}: {what} ({})\n", providers::label(&a.config.provider)));
            }
        }
        for (kind, heading) in [("decision", "Decisions"), ("note", "Notes")] {
            let of_kind: Vec<&NoteInfo> = notes.iter().filter(|n| n.kind == kind).collect();
            if of_kind.is_empty() {
                continue;
            }
            out.push_str(&format!("\n## {heading}\n\n"));
            for n in of_kind.iter().take(INDEX_LIMIT) {
                let link = n.path.trim_end_matches(".md");
                match &n.status {
                    Some(st) if !st.is_empty() => out.push_str(&format!("- [[{link}|{}]] · {st}\n", n.title)),
                    _ => out.push_str(&format!("- [[{link}|{}]]\n", n.title)),
                }
            }
            if of_kind.len() > INDEX_LIMIT {
                out.push_str(&format!("- …and {} more in {heading}/\n", of_kind.len() - INDEX_LIMIT));
            }
        }
        fs::write(self.root.join(INDEX), out)?;
        Ok(())
    }
}

/// The final check's page, at the vault root.
pub const FINAL_CHECK: &str = "Final check.md";

/// Files attached to the What, inside the vault so the sandbox sees them.
pub const ATTACH_DIR: &str = "Attachments";

impl Vault {
    pub fn attachments(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join(ATTACH_DIR))
            .map(|d| d.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Copy files in; a name that's taken gets " 2", " 3"… Returns the names used.
    pub fn attach(&self, paths: &[String]) -> Result<Vec<String>> {
        let dir = self.root.join(ATTACH_DIR);
        fs::create_dir_all(&dir)?;
        let mut names = vec![];
        for p in paths {
            let src = Path::new(p);
            if !src.is_file() {
                continue;
            }
            let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
            let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let mut name = format!("{stem}{ext}");
            let mut n = 2;
            while dir.join(&name).exists() {
                name = format!("{stem} {n}{ext}");
                n += 1;
            }
            fs::copy(src, dir.join(&name))?;
            names.push(name);
        }
        Ok(names)
    }

    pub fn detach(&self, name: &str) -> Result<()> {
        if name.contains('/') || name.starts_with('.') {
            anyhow::bail!("bad file name");
        }
        fs::remove_file(self.root.join(ATTACH_DIR).join(name))?;
        Ok(())
    }

    /// Text of small text attachments, for prompts that can't open files (Clarify).
    pub fn attachment_text(&self) -> String {
        let mut out = String::new();
        for f in self.attachments() {
            let p = self.root.join(ATTACH_DIR).join(&f);
            let small_text = matches!(p.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref(), Some("md" | "txt" | "csv" | "json"))
                && fs::metadata(&p).map(|m| m.len() < 20_000).unwrap_or(false);
            match small_text.then(|| fs::read_to_string(&p).ok()).flatten() {
                Some(t) => out.push_str(&format!("\n[Attached: {f}]\n{t}\n")),
                None => out.push_str(&format!("\n[Attached: {f}]\n")),
            }
        }
        out
    }
}

impl crate::hub::Hub {
    /// Rewrite the project's vault index. Best effort: a missing project
    /// folder never blocks anything else.
    pub(crate) fn refresh_vault(&self, project_id: Id) {
        let Ok(p) = self.project(project_id) else { return };
        let team = self.list_agents(project_id).unwrap_or_default();
        let v = Vault::for_project(&p);
        if !v.root().join(crate::scores::NOTE).exists() {
            self.write_scores_note(&p, &self.scores_note());
        }
        self.write_research_note(&p);
        if let Err(e) = v.write_index(&p, &team) {
            tracing::warn!("couldn't update the team vault: {e}");
        }
    }

    /// Keep an agent's page with it when it is renamed.
    pub(crate) fn move_agent_page(&self, agent: &Agent, new: &str) {
        self.move_agent_pages(agent.project_id, &[(agent.name.clone(), new.to_owned())]);
    }

    /// The same for several agents of one project: (old name, new name).
    pub(crate) fn move_agent_pages(&self, project_id: Id, names: &[(String, String)]) {
        if let Ok(p) = self.project(project_id) {
            Vault::for_project(&p).rename_agent_pages(names);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        Project {
            id: uuid::Uuid::new_v4(),
            name: "Demo".into(),
            folder: dir.display().to_string(),
            settings: ProjectSettings { goal: "Ship the page".into(), ..Default::default() },
            created_at: Utc::now(),
        }
    }

    #[test]
    fn titles_are_safe_file_names() {
        assert_eq!(file_title("Build: the [page] / v2?"), "Build the page v2");
        assert_eq!(file_title("../../etc"), "etc");
        assert_eq!(file_title("   "), "Untitled");
    }

    #[test]
    fn agents_can_swap_names_and_keep_their_pages() -> Result<()> {
        let v = Vault::for_project(&project());
        let dir = v.root().join("Agents");
        fs::create_dir_all(&dir)?;
        // "#" can't be in a page's file name.
        for name in ["M", "M 2", "N", "Gone"] {
            fs::write(dir.join(format!("{name}.md")), format!("---\n---\n# {name}\nfrom {name}\n"))?;
        }
        let pairs = [("M", "M #2"), ("M #2", "M"), ("N", "Gone")].map(|(a, b)| (a.to_owned(), b.to_owned()));
        v.rename_agent_pages(&pairs);
        let page = |name: &str| fs::read_to_string(dir.join(format!("{name}.md"))).unwrap();
        assert!(page("M").contains("# M\nfrom M 2"));
        assert!(page("M 2").contains("# M 2\nfrom M\n"));
        // "Gone" has a page already: both stay as they were.
        assert!(page("N").contains("from N") && page("Gone").contains("from Gone"));
        assert_eq!(fs::read_dir(&dir)?.count(), 4);
        Ok(())
    }

    #[test]
    fn agent_pages_index_and_paths() -> Result<()> {
        let p = project();
        let v = Vault::for_project(&p);
        let agent = Agent {
            id: uuid::Uuid::new_v4(),
            project_id: p.id,
            name: "Hydrogen · medium".into(),
            config: AgentConfig {
                provider: Provider::Antigravity,
                model: Some("gemini-4-hydrogen".into()),
                effort: Some("medium".into()),
                chat_only: false,
                role: crate::roles::preset(crate::roles::WORKER),
                trust: TrustLevel::High,
                can_message_team: true,
                part: Some("Research the market".into()),
                why: Some("Top research score we can use".into()),
                standing_rules: vec![],
            },
            created_at: Utc::now(),
        };
        let rel = v.agent_page("Lead", &agent, "Compare three competitors")?;
        assert_eq!(rel, "Agents/Hydrogen · medium.md");
        let again = v.write_note("agent", "Hydrogen · medium", "Hydrogen · medium", "Found three.", Some("done"), &[])?;
        assert_eq!(again, rel);
        let text = v.read(&rel)?;
        assert!(text.contains("part: Research the market") && text.contains("Why this model:** Top research") && text.contains("status: done") && text.contains("Found three."));
        v.write_note("note", "Competitor research", "Hydrogen", "Three pages compared.", None, &[])?;
        v.write_index(&p, std::slice::from_ref(&agent))?;
        let index = v.read("Index")?;
        assert!(index.contains("Ship the page"));
        assert!(index.contains("[[Agents/Hydrogen · medium|Hydrogen · medium]]: Research the market"));
        assert!(index.contains("[[Notes/Competitor research|Competitor research]]"));
        // An update sets the extra fields too; the lists grow, and a summary
        // that no longer fits the newest entry goes.
        let fields = |s, f| [("summary", s), ("from", f)];
        let rel = v.write_note("note", "Competitor research", "Hydrogen", "Four now.", None, &fields("Four\nof them.", "Agents/A.md"))?;
        v.write_note("note", "Competitor research", "Hydrogen", "Five now.", None, &fields("", "Agents/A.md | Notes/B.md"))?;
        let text = v.read(&rel)?;
        assert!(!text.contains("summary: ") && text.contains("from: Agents/A.md | Notes/B.md\n") && text.contains("Four now."));
        v.rename_agent_pages(&[("Hydrogen · medium".into(), "Hydrogen · high".into())]);
        assert!(v.read("Agents/Hydrogen · high.md")?.contains("was: Hydrogen · medium\n"));
        assert!(v.read("../secret").is_err());
        assert!(v.read("/etc/passwd").is_err());
        Ok(())
    }
}
