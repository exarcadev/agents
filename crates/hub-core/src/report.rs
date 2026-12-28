//! The project report: when a run ends, a talk-only model (the lead's, unless
//! you told the lead otherwise) reads the vault (agent pages, decisions, the final
//! check) and writes one page that
//! explains the whole project. Saved as output/Project report.md, with a copy
//! in the vault, where the Notes page finds it.

use anyhow::{bail, Result};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::hub::Hub;
use crate::model::*;
use crate::results::OUTPUT_DIR;
use crate::vault::Vault;

pub const REPORT_FILE: &str = "Project report.md";
/// Earlier reports, kept when a report is rewritten.
pub const REPORTS_DIR: &str = "reports";
const MAX_SOURCE: usize = 120_000;

const BRIEF: &str = "Write the project report: one Markdown page that explains this whole project to the owner, who is not \
technical. Plain language, concrete, no filler; use only what the material below says (say so when something is unknown). \
Sections, in order:\n\
# <project name>: project report\n\
## The goal (the What, and the success checklist with what was met)\n\
## The team (the lead, then each part: which model did it and why the lead picked it)\n\
## What each part did (a short paragraph each)\n\
## Decisions and why (including any time the owner changed something)\n\
## What changed along the way (changed goals, extra parts, problems hit)\n\
## What the final check flagged (each issue in plain words, and whether it matters)\n\
## Results (each delivered file with its path in output/ and what it is)\n\
## Technical details, explained (the important technical facts, each followed by what it means in everyday words)\n\
## For next time (short and practical, for the owner: which agents and settings worked well or poorly, wrong assumptions \
that cost time, loops or repeated work, false alarms, and what to change in the team setup for a similar project, including whether the lead's model picks paid off. \
Not a human-style post-mortem.)\n\
Reply with the report only.";

impl Hub {
    /// Everything the reporter reads, as one text.
    fn report_source(&self, p: &Project) -> Result<String> {
        let v = Vault::for_project(p);
        let s = &p.settings;
        let team = self.list_agents(p.id)?;
        let mut out = String::new();
        let _ = writeln!(out, "Project: {}\n\nThe What:\n{}\n", p.name, s.goal.trim());
        if !s.done_criteria.is_empty() {
            out.push_str("Success checklist:\n");
            for d in &s.done_criteria {
                let _ = writeln!(out, "- [{}] {}", if d.checked { "x" } else { " " }, d.text);
            }
        }
        out.push_str("\nTeam:\n");
        for a in &team {
            let what = if crate::roles::is_lead(a) { "lead".to_owned() } else { a.config.part.clone().unwrap_or_else(|| a.config.role.name.clone()) };
            let why = a.config.why.as_deref().map(|w| format!(" (why: {w})")).unwrap_or_default();
            let _ = writeln!(out, "- {}: {what}{why}", a.name);
        }
        if let Ok(files) = self.deliverables(p.id) {
            out.push_str("\nFiles in output/:\n");
            for f in files.iter().filter(|f| !f.path.ends_with(REPORT_FILE)) {
                let _ = writeln!(out, "- {} ({:.1} MB)", f.path, f.bytes as f64 / 1e6);
            }
        }
        let mut pages: Vec<String> = vec![crate::vault::FINAL_CHECK.to_owned()];
        pages.extend(v.list().into_iter().filter(|n| n.kind == "agent" || n.kind == "decision").map(|n| n.path));
        pages.extend(v.list().into_iter().filter(|n| n.kind == "note").map(|n| n.path));
        for page in pages {
            if out.len() > MAX_SOURCE {
                out.push_str("\n(The rest of the vault was left out for length.)\n");
                break;
            }
            if let Ok(t) = v.read(&page) {
                let _ = write!(out, "\n\n===== {page} =====\n{}", t.chars().take(12_000).collect::<String>());
            }
        }
        Ok(out)
    }

    /// How many earlier reports are kept in output/reports/.
    pub fn older_reports(&self, project_id: Id) -> usize {
        let Ok(p) = self.project(project_id) else { return 0 };
        std::fs::read_dir(std::path::Path::new(&p.folder).join(OUTPUT_DIR).join(REPORTS_DIR))
            .map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "md")).count())
            .unwrap_or(0)
    }

    /// Write the report now. Returns the path inside the project folder.
    pub async fn write_report(self: &Arc<Self>, project_id: Id) -> Result<String> {
        let p = self.project(project_id)?;
        let source = self.report_source(&p)?;
        let mut prompt = format!("{BRIEF}\n");
        if let Some(about) = self.about_me_for_prompt() {
            prompt.push_str(&about);
        }
        let _ = write!(prompt, "\n[The project material]\n{source}\n");
        self.board(project_id, "Writing the project report…");
        let mut seat = self.report_model(&p.settings, &self.list_agents(project_id)?.into_iter().map(|a| a.config).collect::<Vec<_>>());
        seat.chat_only = Some(true);
        let text = crate::ask::ask_model(&seat, &p.folder, &prompt).await?;
        let text = text.trim();
        if text.len() < 200 {
            bail!("the report came back empty");
        }
        let dir = std::path::Path::new(&p.folder).join(OUTPUT_DIR);
        std::fs::create_dir_all(&dir)?;
        // Never lose a report: the previous one moves to output/reports/.
        let current = dir.join(REPORT_FILE);
        if current.exists() {
            let when = std::fs::metadata(&current)
                .and_then(|m| m.modified())
                .map(chrono::DateTime::<chrono::Local>::from)
                .unwrap_or_else(|_| chrono::Local::now());
            let old = dir.join(REPORTS_DIR);
            std::fs::create_dir_all(&old)?;
            let mut target = old.join(format!("Project report ({}).md", when.format("%Y-%m-%d %H.%M")));
            let mut n = 2;
            while target.exists() {
                target = old.join(format!("Project report ({}) {n}.md", when.format("%Y-%m-%d %H.%M")));
                n += 1;
            }
            std::fs::rename(&current, &target)?;
        }
        let by = format!(
            "\n\n---\n_Written by {} on {}._\n",
            [crate::providers::model_label(&seat.provider, Some(&seat.model)), seat.effort.clone().unwrap_or_default()]
                .iter()
                .filter(|x| !x.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" · "),
            chrono::Local::now().format("%b %-d, %Y at %-I:%M %p")
        );
        std::fs::write(&current, format!("{text}{by}"))?;
        let v = Vault::for_project(&p);
        let _ = std::fs::write(
            v.root().join("Report.md"),
            format!("{text}\n\n---\nAlso saved as output/{REPORT_FILE}. Back to [[Index]]\n"),
        );
        self.refresh_vault(project_id);
        let rel = format!("{OUTPUT_DIR}/{REPORT_FILE}");
        self.board(project_id, format!("The project report is ready: {rel} (also under Made in Notes)."));
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(project_id) });
        Ok(rel)
    }
}
