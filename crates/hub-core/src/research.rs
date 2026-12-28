//! The lead's own benchmark research: before it splits the work, the lead
//! searches the web for current results on every model the owner can use and
//! writes down which model is best at which kind of work, with sources. The
//! research is kept app-wide (and copied into each project's vault as
//! "Model research.md"), so it is reused until it is a week old or a model
//! comes out that it doesn't cover. The app refuses to split work until it's
//! saved with scores from enough independent sites, each with its date and
//! link (`check`); a site that's down or lacks the models is noted instead.
//! After a few refusals in a row it takes what there is, for a day.

use anyhow::{bail, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use crate::hub::Hub;
use crate::model::Id;
use crate::scores::{cell, is_vendor_source, model_key, usable_models, Usable};
use crate::vault::Vault;

pub const NOTE: &str = "Model research.md";
const KEY: &str = "model_research";
/// Added to who did the research once the owner has changed its text.
pub(crate) const EDITED: &str = " (text edited by the owner)";
/// Who did research that you wrote yourself.
pub(crate) const BY_YOU: &str = "you";
/// Research older than this is done again.
pub const MAX_AGE_DAYS: i64 = 7;

/// How many different sites the scores must come from.
pub const MIN_SITES: usize = 5;
/// Research with scores from fewer sites (the rest were down) is reused this long.
const THIN_DAYS: i64 = 1;
/// After this many refusals in a row, a lead's research is saved with its gaps.
const MAX_REFUSALS: u32 = 3;
/// Shorter texts than this can't be the research.
const MIN_TEXT: usize = 200;

/// An independent site that publishes benchmark results.
struct Site {
    name: &'static str,
    host: &'static str,
    /// What the link's path must start with, when only part of the site counts.
    path: &'static str,
    about: &'static str,
}

const AA: &str = "Artificial Analysis";

/// Where the scores may come from. Only sites whose terms and robots.txt
/// don't rule out reading by an automated agent (checked December 2026).
const SITES: [Site; 7] = [
    Site { name: "Vals.ai", host: "vals.ai", path: "/", about: "vals.ai/benchmarks: Vals Index, coding, finance, legal" },
    Site { name: "Epoch AI", host: "epoch.ai", path: "/", about: "epoch.ai/benchmarks: its own tests and many others' results" },
    Site {
        name: "Arena",
        host: "huggingface.co",
        path: "/datasets/lmarena-ai/",
        about: "people's votes on text, web, vision and search, read from its open dataset at huggingface.co/datasets/lmarena-ai/leaderboard-dataset, never from arena.ai or lmarena.ai",
    },
    Site { name: "SWE-bench", host: "swebench.com", path: "/", about: "swebench.com: fixing real code issues" },
    Site { name: "Terminal-Bench", host: "tbench.ai", path: "/", about: "tbench.ai/leaderboard: long terminal work" },
    Site { name: "LiveBench", host: "livebench.ai", path: "/", about: "livebench.ai: long tasks, coding, reasoning" },
    Site { name: "Scale Labs", host: "labs.scale.com", path: "/", about: "labs.scale.com/leaderboard: SEAL, Humanity's Last Exam, tool use" },
];

/// Sites whose terms forbid reading by automated tools, and what to do instead.
const OFF_LIMITS: [(&str, &str); 4] = [
    ("artificialanalysis.ai", "with the owner's own key the app puts its scores in Model scores; without one, leave it out"),
    ("arena.ai", "use its open dataset, huggingface.co/datasets/lmarena-ai/leaderboard-dataset"),
    ("lmarena.ai", "use its open dataset, huggingface.co/datasets/lmarena-ai/leaderboard-dataset"),
    ("arcprize.org", "leave it out"),
];

fn on_host(url: &reqwest::Url, host: &str) -> bool {
    url.host_str().is_some_and(|h| h == host || h.strip_suffix(host).is_some_and(|sub| sub.ends_with('.')))
}

/// Why agents may not read this page, when its site's terms forbid it.
pub fn off_limits(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    OFF_LIMITS.iter().find(|(h, _)| on_host(&u, h)).map(|(h, instead)| format!("{h}'s terms don't allow automated reading: {instead}"))
}

/// A link without its query and fragment.
fn page_of(url: &str) -> Option<String> {
    let mut u = reqwest::Url::parse(url).ok()?;
    u.set_query(None);
    u.set_fragment(None);
    Some(u.to_string())
}

/// The listed site a link belongs to.
fn site_of(url: &str) -> Option<&'static str> {
    let u = reqwest::Url::parse(url).ok()?;
    if on_host(&u, "artificialanalysis.ai") {
        return Some(AA);
    }
    SITES.iter().find(|s| on_host(&u, s.host) && u.path().starts_with(s.path)).map(|s| s.name)
}

/// The kinds of work the research ranks models for.
pub const KINDS: &str = "agentic coding (large changes, terminal work), quick coding fixes, research and web browsing, \
fact-checking, writing and editing, planning and reasoning (math, science), reading images and charts, listening to audio, \
very long documents, and speed and cost";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    researched_at: String,
    by: String,
    /// The usable models (by key) when it was written.
    models: Vec<String>,
    text: String,
    /// The scores behind it. Empty in research saved before these were
    /// required, and in a text only the owner wrote.
    #[serde(default)]
    scores: Vec<Found>,
    #[serde(default)]
    skipped: Vec<Skipped>,
    /// Usable models (by name) no site had a score for.
    #[serde(default)]
    unscored: Vec<String>,
    /// Saved as it was after several refusals, with what was wrong left out.
    #[serde(default)]
    gaps: bool,
    /// Scores left out of it then, and why.
    #[serde(default)]
    left_out: Vec<String>,
}

impl Saved {
    /// The listed sites the scores came from.
    fn sites(&self) -> BTreeSet<&'static str> {
        sites_in(&self.scores)
    }

    /// How long it's reused.
    fn days(&self) -> i64 {
        if self.gaps || self.sites().len() < MIN_SITES { THIN_DAYS } else { MAX_AGE_DAYS }
    }
}

fn sites_in(scores: &[Found]) -> BTreeSet<&'static str> {
    scores.iter().filter_map(|f| site_of(&f.url)).collect()
}

/// A score the lead found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    model: String,
    benchmark: String,
    /// As the site gives it: "62.1%", "1487".
    score: String,
    date: String,
    url: String,
    #[serde(default)]
    self_reported: bool,
}

/// A listed site that gave no scores, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Skipped {
    site: String,
    reason: String,
}

struct Checked {
    /// Why scores were left out (only when lenient).
    left_out: Vec<String>,
    scores: Vec<Found>,
    skipped: Vec<Skipped>,
    unscored: Vec<String>,
}

/// The usable model a name means: by its version, or by the name it's listed
/// under when that has none.
fn usable_key(name: &str, usable: &BTreeMap<String, Usable>) -> Option<String> {
    model_key(name)
        .filter(|k| usable.contains_key(k))
        .or_else(|| usable.iter().find(|(_, u)| u.name.eq_ignore_ascii_case(name.trim())).map(|(k, _)| k.clone()))
}

/// The usable models a list names, and the entries that name none. A lead may
/// put several names in one entry ("GPT-5.6 Luna; GPT-6 Sol.").
fn named_models(entries: &[Value], usable: &BTreeMap<String, Usable>) -> (BTreeSet<String>, Vec<String>) {
    let (mut keys, mut unread) = (BTreeSet::new(), vec![]);
    let key = |s: &str| {
        let s = s.trim().trim_end_matches('.').trim();
        let bare = s.split(" (").next().unwrap_or(s).trim_end_matches(" local");
        usable_key(s, usable).or_else(|| usable_key(bare, usable))
    };
    for e in entries.iter().filter_map(Value::as_str) {
        if let Some((k, _)) = usable.iter().find(|(_, u)| u.name.eq_ignore_ascii_case(e.trim())) {
            keys.insert(k.clone());
            continue;
        }
        // Commas in brackets are part of a note: "Luna (Codex, no scores)".
        let mut depth = 0;
        let marked: String = e
            .replace(" · ", ";")
            .chars()
            .map(|c| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    ';' | ',' | '\n' if depth <= 0 => return '\n',
                    _ => {}
                }
                c
            })
            .collect();
        for piece in marked.split('\n').flat_map(|p| p.split(" and ")).filter(|p| !p.trim().is_empty()) {
            match key(piece) {
                Some(k) => _ = keys.insert(k),
                None => unread.push(piece.trim().to_owned()),
            }
        }
    }
    (keys, unread)
}

/// The one listed site a skipped entry names. None when it names several, so
/// one line can't wave them all through.
fn skipped_site(name: &str) -> Option<&'static str> {
    let plain = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    let mut hits = SITES.iter().filter(|s| plain(name).contains(&plain(s.name)));
    hits.next().filter(|_| hits.next().is_none()).map(|s| s.name)
}

/// What the app already has from its own daily fetch.
#[derive(Debug, Clone, Copy, Default)]
struct Have {
    aa: bool,
    vals: bool,
}

/// Check the research a lead wants to save. Everything that's missing comes
/// back in one answer, so it can be fixed in one go. With `lenient`, nothing
/// is refused: bad scores are left out, and what's missing is written down.
fn check(args: &Value, usable: &BTreeMap<String, Usable>, have: Have, lenient: bool) -> Result<Checked> {
    let text = |v: &Value, k: &str| match v.get(k) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let rows = |k: &str| args.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut wrong: Vec<String> = vec![];

    let mut scores: Vec<Found> = vec![];
    let mut lost: BTreeSet<&'static str> = BTreeSet::new();
    let tomorrow = Utc::now().date_naive() + chrono::Duration::days(1);
    for (i, v) in rows("scores").iter().enumerate() {
        let wrong_before = wrong.len();
        let f = Found {
            model: text(v, "model"),
            benchmark: text(v, "benchmark"),
            score: text(v, "score"),
            date: text(v, "date"),
            url: text(v, "url"),
            self_reported: false,
        };
        let row = format!("score {}", i + 1);
        if f.model.is_empty() || f.benchmark.is_empty() {
            wrong.push(format!("{row} needs a model and a benchmark"));
            continue;
        }
        if !f.score.chars().any(|c| c.is_ascii_digit()) {
            wrong.push(format!("{row} ({}) needs the number", f.model));
        }
        if !NaiveDate::parse_from_str(&f.date, "%Y-%m-%d").is_ok_and(|d| d <= tomorrow) {
            wrong.push(format!("{row} ({}) needs a date like 2026-01-31: the one the page gives, or the day you read it", f.model));
        }
        if !reqwest::Url::parse(&f.url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some() && u.username().is_empty() && u.password().is_none()) {
            wrong.push(format!("{row} ({}) needs the https:// link of the page the number is on", f.model));
        } else if let Some(why) = off_limits(&f.url).filter(|_| !(have.aa && site_of(&f.url) == Some(AA))) {
            wrong.push(format!("{row} ({}): {why}", f.model));
        }
        let self_reported = is_vendor_source(&f.model, &f.url);
        if !lenient || wrong.len() == wrong_before {
            scores.push(Found { self_reported, ..f });
        } else {
            lost.extend(site_of(&f.url));
        }
    }
    let left_out = if lenient { wrong.clone() } else { vec![] };
    // Scores of models the owner can't use say nothing about the choice.
    let ours = |m: &str| usable.is_empty() || usable_key(m, usable).is_some();
    scores.retain(|f| ours(&f.model));

    let mut skipped: Vec<Skipped> = rows("skipped_sites")
        .iter()
        .map(|v| Skipped { site: text(v, "site"), reason: text(v, "reason") })
        .filter(|s| !s.site.is_empty() && !s.reason.is_empty())
        .collect();
    let found = sites_in(&scores);
    if found.len() < MIN_SITES {
        // A site that's down never holds up the work, but each one has to
        // have been tried.
        let tried = |name: &str| found.contains(name) || skipped.iter().any(|s| skipped_site(&s.site) == Some(name));
        if have.vals && !found.contains("Vals.ai") {
            wrong.push("Model scores already has Vals.ai scores for these models: use them, with their links".into());
        }
        let left: Vec<&str> = SITES.iter().map(|s| s.name).filter(|n| !tried(n)).collect();
        if lenient {
            let plain = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
            // Several sites skipped in one entry are in the note as they are.
            let named = |n: &str| skipped.iter().any(|s| plain(&s.site).contains(&plain(n)));
            let more: Vec<Skipped> = left
                .iter()
                .filter(|n| !named(n))
                .map(|n| {
                    let reason = match *n {
                        n if lost.contains(n) => "its scores were left out, see below",
                        "Vals.ai" if have.vals => "its scores are in [[Model scores]]",
                        _ => "no scores given",
                    };
                    Skipped { site: (*n).to_owned(), reason: reason.into() }
                })
                .collect();
            skipped.extend(more);
        } else if !left.is_empty() {
            wrong.push(format!(
                "scores come from {} of the listed sites and at least {MIN_SITES} are needed. Not tried yet: {}. If one is down or has none of these models, put it in skipped_sites with the reason, one entry per site",
                found.len(),
                left.join(", ")
            ));
        }
    }

    let (given, unread) = named_models(&rows("models_without_scores"), usable);
    let has: BTreeSet<String> = scores.iter().filter_map(|f| usable_key(&f.model, usable)).collect();
    let none: Vec<(&String, &Usable)> = usable.iter().filter(|(k, _)| !has.contains(*k)).collect();
    let missing: Vec<&str> = none.iter().filter(|(k, _)| !given.contains(*k)).map(|(_, u)| u.name.as_str()).collect();
    if !missing.is_empty() {
        let mut w = format!("no score for {}. Look for one, or list it in models_without_scores if no site has it", missing.join(", "));
        if !unread.is_empty() {
            w.push_str(&format!(
                ". These entries in models_without_scores aren't any of the owner's models: {}. Give one model per entry, spelled as in this message",
                unread.iter().map(|u| format!("\"{u}\"")).collect::<Vec<_>>().join(", ")
            ));
        }
        wrong.push(w);
    }
    if !wrong.is_empty() && !lenient {
        bail!("not saved yet:\n- {}", wrong.join("\n- "));
    }
    Ok(Checked { left_out, scores, skipped, unscored: none.into_iter().map(|(_, u)| u.name.clone()).collect() })
}

/// How current the research is, for the lead's prompt and the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchStatus {
    pub researched_at: Option<String>,
    pub by: Option<String>,
    /// How many of the listed sites its scores came from.
    pub sites: usize,
    /// For how many days it's reused: a week, or a day when few sites had scores
    /// or it has gaps.
    pub reuse_days: i64,
    /// Usable models the research doesn't cover yet.
    pub new_models: Vec<String>,
    pub needed: bool,
    /// Why it's needed, in plain words.
    pub reason: Option<String>,
}

impl Hub {
    fn saved_research(&self) -> Option<Saved> {
        self.store().get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
    }

    pub fn research_status(&self) -> ResearchStatus {
        let usable = usable_models(&self.model_catalog());
        let mut saved = self.saved_research();
        // Research saved before the model lists loaded (or put in by hand)
        // covers the models as they are the first time we can see them.
        if let Some(s) = saved.as_mut().filter(|s| s.models.is_empty() && !usable.is_empty()) {
            s.models = usable.keys().cloned().collect();
            if let Ok(j) = serde_json::to_string(&*s) {
                let _ = self.store().set_setting(KEY, &j);
            }
        }
        let Some(s) = saved else {
            return ResearchStatus { researched_at: None, by: None, sites: 0, reuse_days: MAX_AGE_DAYS, new_models: vec![], needed: true, reason: Some("there's no research yet".into()) };
        };
        let had: BTreeSet<&String> = s.models.iter().collect();
        let new_models: Vec<String> = usable.iter().filter(|(k, _)| !had.contains(k)).map(|(_, u)| u.name.clone()).collect();
        let age = DateTime::parse_from_rfc3339(&s.researched_at).map(|t| Utc::now().signed_duration_since(t)).ok();
        let sites = s.sites().len();
        let days = s.days();
        let old = age.is_none_or(|a| a > chrono::Duration::days(days));
        let checked = !s.scores.is_empty() || !s.skipped.is_empty();
        let reason = if !checked {
            Some("it has no scores with dates and links yet".into())
        } else if !new_models.is_empty() {
            Some(format!("new models since the last research: {}", new_models.join(", ")))
        } else if old {
            Some(if s.gaps {
                "the last research had gaps and is more than a day old".into()
            } else if days == THIN_DAYS {
                format!("the last research found scores on only {sites} sites, more than a day ago")
            } else {
                format!("the last research is more than {MAX_AGE_DAYS} days old")
            })
        } else {
            None
        };
        ResearchStatus { researched_at: Some(s.researched_at).filter(|t| !t.is_empty()), by: Some(s.by), sites, reuse_days: days, new_models, needed: reason.is_some(), reason }
    }

    /// What the lead is told before it splits the work: reuse the research,
    /// or do it first (and on which models).
    pub fn research_brief(&self) -> String {
        let st = self.research_status();
        let usable: Vec<String> = usable_models(&self.model_catalog()).into_values().map(|u| format!("{} ({})", u.name, u.via.into_iter().collect::<Vec<_>>().join(", "))).collect();
        if !st.needed {
            let when = st.researched_at.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default();
            return format!(
                "Model research: current (done {when} by {}, and no new models since). Read it (read_vault with path \"{NOTE}\") \
                 together with Model scores, and use it; don't research again. If you learn something it gets wrong or lacks, save the \
                 whole research again with save_model_research, keeping what still holds.",
                st.by.unwrap_or_default()
            );
        }
        let sites: Vec<String> = SITES.iter().map(|x| format!("{} ({})", x.name, x.about)).collect();
        let owners = if st.by.as_deref().is_some_and(|b| b == BY_YOU || b.ends_with(EDITED)) {
            " The owner wrote or edited its text themselves: keep what they say in it, such as which models to compare."
        } else {
            ""
        };
        let aa = if self.has_aa_scores() {
            "Artificial Analysis counts as one more site: take its numbers and links from the Model scores note, don't open its website."
        } else {
            "Don't open artificialanalysis.ai: its terms don't allow automated reading, and its scores need the owner's own key."
        };
        format!(
            "Model research: do it first, because {}. split_work is refused until it's saved. Search the web yourself for the newest \
             benchmark results on EVERY model the owner can use, not only the ones you know: {}. Get scores from at least {MIN_SITES} \
             of these independent sites, more if you can: {}. {aa} Don't read arena.ai, lmarena.ai or arcprize.org either. The labs' \
             own announcements and model cards are worth adding, but they're self-reported and don't count as one of the {MIN_SITES}. \
             If a site is down or lacks these models, note it in skipped_sites and go on. Read the Model scores note and the current \
             {NOTE} (if there is one) too, and update it rather than start over.{owners} Then decide, for each \
             kind of work ({KINDS}), which of these models is best and which is the best cheaper or faster choice, comparing what the \
             different sites say; say where they disagree. Save it with save_model_research: every score you used with its date and \
             link, and a short text (a table by kind of work). It is reused by every project until it's {MAX_AGE_DAYS} days old or a \
             new model comes out, so it's worth doing well once.",
            st.reason.unwrap_or_default(),
            if usable.is_empty() { "(the model lists haven't loaded yet; use the models in Model scores)".into() } else { usable.join("; ") },
            sites.join("; ")
        )
    }

    /// Refuses a split while the research is missing or out of date.
    pub(crate) fn need_research(&self) -> Result<()> {
        if self.research_status().needed {
            bail!("nothing was split: the model research has to be saved first. {}", self.research_brief());
        }
        Ok(())
    }

    #[cfg(test)]
    fn research_text(&self) -> String {
        self.saved_research().map(|s| s.text).unwrap_or_default()
    }

    /// The lead's research, through save_model_research: its links are
    /// opened first, so a made-up page doesn't get in.
    /// After a few refusals in a row it's saved with its gaps, for a day: the
    /// research is there to help the split, not to leave the owner stuck. Never
    /// while there's current research, which it would replace.
    pub(crate) async fn save_lead_research(&self, lead: Id, by: &str, args: &Value) -> Result<String> {
        let lenient = self.research_status().needed && self.research_refused.lock().unwrap().get(&lead).is_some_and(|n| *n >= MAX_REFUSALS);
        let saved = self.try_lead_research(by, args, lenient).await;
        let mut refused = self.research_refused.lock().unwrap();
        match &saved {
            Ok(_) => refused.clear(),
            Err(_) => *refused.entry(lead).or_default() += 1,
        }
        saved
    }

    async fn try_lead_research(&self, by: &str, args: &Value, lenient: bool) -> Result<String> {
        let mut checked = check(args, &usable_models(&self.model_catalog()), self.have(), lenient)?;
        let dead = self.dead_links(&checked.scores).await;
        if !lenient {
            if !dead.is_empty() {
                bail!("not saved yet: these pages don't exist, so give the page where you saw the number:\n- {}", dead.join("\n- "));
            }
            return self.save_research(by, args);
        }
        if !dead.is_empty() {
            let mut args = args.clone();
            if let Some(rows) = args.get_mut("scores").and_then(Value::as_array_mut) {
                rows.retain(|r| !r.get("url").and_then(Value::as_str).and_then(page_of).is_some_and(|u| dead.contains(&u)));
            }
            let before = checked.left_out;
            checked = check(&args, &usable_models(&self.model_catalog()), self.have(), true)?;
            checked.left_out = before;
            checked.left_out.extend(dead.iter().map(|d| format!("scores from {d}: that page doesn't exist")));
        }
        let left_out = if checked.left_out.is_empty() { String::new() } else { format!(" Scores left out:\n- {}\n", checked.left_out.join("\n- ")) };
        // Too short to be the research: what was there, the owner's words
        // above all, is worth more.
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default().trim();
        match self.saved_research().filter(|s| text.len() < MIN_TEXT && s.text.len() > text.len()) {
            Some(old) => self.keep_research(&old.by, &old.text, checked, true)?,
            None => self.keep_research(by, text, checked, true)?,
        }
        Ok(format!("Saved as {NOTE} with its gaps, and it's done again after a day.{left_out} Don't save it again now. Go on with split_work, don't rely on scores that were left out, and say in your whys where scores are missing."))
    }

    fn have(&self) -> Have {
        Have { aa: self.has_aa_scores(), vals: self.has_vals_scores() }
    }

    /// Links to the listed sites that answer "no such page". Only those sites
    /// are asked, without anything after the ? and without following them
    /// elsewhere: the app itself never opens another address an agent gives
    /// it. One that's down or slow gets the benefit of the doubt.
    async fn dead_links(&self, scores: &[Found]) -> Vec<String> {
        let urls: BTreeSet<String> = scores.iter().filter(|f| site_of(&f.url).is_some_and(|s| s != AA)).filter_map(|f| page_of(&f.url)).collect();
        let Ok(http) = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build() else { return vec![] };
        let mut asks = tokio::task::JoinSet::new();
        for url in urls {
            let http = http.clone();
            asks.spawn(async move {
                let r = http.get(&url).header("user-agent", crate::scores::AGENT).timeout(Duration::from_secs(10)).send().await;
                r.is_ok_and(|r| matches!(r.status().as_u16(), 404 | 410)).then_some(url)
            });
        }
        let mut dead = asks.join_all().await.into_iter().flatten().collect::<Vec<_>>();
        dead.sort();
        dead
    }

    /// Check the research and keep it app-wide, in every project's vault.
    pub fn save_research(&self, by: &str, args: &Value) -> Result<String> {
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default().trim();
        if text.len() < MIN_TEXT {
            bail!("the text is too short to be the research: give the table by kind of work");
        }
        let checked = check(args, &usable_models(&self.model_catalog()), self.have(), false)?;
        let sites = sites_in(&checked.scores).len();
        self.keep_research(by, text, checked, false)?;
        Ok(if sites < MIN_SITES {
            format!("Saved as {NOTE} in every project's vault, with scores from only {sites} sites, so it's done again after a day.")
        } else {
            format!("Saved as {NOTE} in every project's vault. It's reused until it's {MAX_AGE_DAYS} days old or a new model comes out.")
        })
    }

    fn keep_research(&self, by: &str, text: &str, checked: Checked, gaps: bool) -> Result<()> {
        let Checked { left_out, scores, skipped, unscored } = checked;
        let models = usable_models(&self.model_catalog()).into_keys().collect();
        let saved = Saved { researched_at: Utc::now().to_rfc3339(), by: by.to_owned(), models, text: text.to_owned(), scores, skipped, unscored, gaps, left_out };
        self.store().set_setting(KEY, &serde_json::to_string(&saved)?)?;
        self.write_all_research_notes();
        Ok(())
    }

    /// Text as older versions let the owner write it in ⚙. It's still on some
    /// Macs, and leads keep what it says.
    #[cfg(test)]
    fn save_research_text(&self, text: &str) -> Result<String> {
        let mut saved = self.saved_research().unwrap_or_else(|| Saved { by: BY_YOU.into(), ..Default::default() });
        saved.text = text.trim().to_owned();
        if !saved.by.ends_with(EDITED) && saved.by != BY_YOU {
            saved.by.push_str(EDITED);
        }
        self.store().set_setting(KEY, &serde_json::to_string(&saved)?)?;
        self.write_all_research_notes();
        Ok(if self.research_status().needed {
            "Saved. The lead adds current scores to it before it next splits work.".into()
        } else {
            "Saved in every project's vault.".to_owned()
        })
    }

    /// The owner took their Artificial Analysis key away: its scores go too.
    pub(crate) fn drop_aa_research(&self) -> Result<()> {
        let Some(mut s) = self.saved_research() else { return Ok(()) };
        s.scores.retain(|f| site_of(&f.url) != Some(AA));
        self.store().set_setting(KEY, &serde_json::to_string(&s)?)?;
        self.write_all_research_notes();
        Ok(())
    }

    fn research_note(&self) -> Option<String> {
        let s = self.saved_research()?;
        let when = DateTime::parse_from_rfc3339(&s.researched_at)
            .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|_| "not yet".into());
        let mut out = format!(
            "---\ntype: model-research\nresearched: {when}\nby: {}\n---\n\n# Model research\n\nBack to [[Index]] · [[Model scores]]\n\n\
             Which model is best at which kind of work, researched on the web by a project lead. Reused for {}, \
             or until a new model comes out.\n\n{}\n",
            s.by,
            if s.gaps { "a day, because it has gaps".to_owned() } else if s.days() == THIN_DAYS { "a day, because few sites had scores".to_owned() } else { format!("{MAX_AGE_DAYS} days") },
            s.text
        );
        if !s.scores.is_empty() {
            out.push_str("\n## Scores it's based on\n\n| Model | Benchmark | Score | Date | Source |\n|---|---|---|---|---|\n");
            for f in &s.scores {
                let from = site_of(&f.url).map(str::to_owned).unwrap_or_else(|| crate::scores::host(&f.url));
                let own = if f.self_reported { " (self-reported)" } else { "" };
                out.push_str(&format!("| {} | {} | {}{own} | {} | [{from}]({}) |\n", cell(&f.model), cell(&f.benchmark), cell(&f.score), f.date, cell(&f.url)));
            }
        }
        if s.sites().contains(AA) || s.text.contains(AA) {
            out.push_str(&format!("\n{}\n", crate::scores::AA_CREDIT));
        }
        if !s.skipped.is_empty() {
            out.push_str("\n## Sites without scores\n\n");
            for x in &s.skipped {
                out.push_str(&format!("- {}: {}\n", cell(&x.site), cell(&x.reason)));
            }
        }
        if !s.left_out.is_empty() {
            out.push_str("\n## Scores left out\n\n");
            for x in &s.left_out {
                out.push_str(&format!("- {}\n", cell(x)));
            }
        }
        if !s.unscored.is_empty() {
            out.push_str(&format!("\nNo scores found yet for: {}.\n", s.unscored.join(", ")));
        }
        Some(out)
    }

    pub(crate) fn write_research_note(&self, project: &crate::model::Project) {
        let Some(text) = self.research_note() else { return };
        let v = Vault::for_project(project);
        if v.ensure().is_ok() {
            let path = v.root().join(NOTE);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                let _ = std::fs::write(path, text);
            }
        }
    }

    fn write_all_research_notes(&self) {
        for p in self.list_projects().unwrap_or_default() {
            if !p.settings.archived {
                self.write_research_note(&p);
                self.refresh_vault(p.id);
            }
        }
    }
}

/// Complete research for tests that split work.
#[cfg(test)]
pub(crate) fn sample(models: &[&str]) -> Value {
    let urls = [
        "https://www.vals.ai/benchmarks/vals_index",
        "https://epoch.ai/benchmarks",
        "https://huggingface.co/datasets/lmarena-ai/leaderboard-dataset",
        "https://www.swebench.com/",
        "https://www.tbench.ai/leaderboard",
    ];
    let scores: Vec<Value> = models
        .iter()
        .flat_map(|m| urls.iter().map(move |u| serde_json::json!({ "model": m, "benchmark": "Coding", "score": "62.1%", "date": "2026-12-01", "url": u })))
        .collect();
    serde_json::json!({ "text": "| Kind | Best |\n|---|---|\n| coding | GPT-6.3 Astra |\n".repeat(10), "scores": scores })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn hub_with(ids: &[&str]) -> Result<std::sync::Arc<Hub>> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        models(&hub, ids)?;
        Ok(hub)
    }

    fn models(hub: &Hub, ids: &[&str]) -> Result<()> {
        let cat = json!({ "codex": ids.iter().map(|i| json!({ "id": i, "label": i })).collect::<Vec<_>>() });
        hub.store().set_setting("model_catalog", &cat.to_string())
    }

    fn aged(hub: &Hub, days: i64) -> Result<()> {
        let mut s = hub.saved_research().unwrap();
        s.researched_at = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        hub.store().set_setting(KEY, &serde_json::to_string(&s)?)
    }

    fn without(mut v: Value, host: &str) -> Value {
        v["scores"].as_array_mut().unwrap().retain(|s| !s["url"].as_str().unwrap().contains(host));
        v
    }

    #[tokio::test]
    async fn research_is_reused_until_its_old_or_a_new_model_comes_out() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra"]).await?;
        assert!(hub.research_status().needed && hub.need_research().is_err());
        assert!(hub.research_brief().contains("do it first"));
        hub.save_research("Opus", &sample(&["GPT-6.3 Astra"]))?;
        let st = hub.research_status();
        assert!(!st.needed && st.sites == 5);
        assert!(hub.need_research().is_ok() && hub.research_brief().contains("don't research again"));
        aged(&hub, 6)?;
        assert!(!hub.research_status().needed);
        aged(&hub, 8)?;
        assert!(hub.research_status().reason.unwrap().contains("7 days"));
        aged(&hub, 0)?;
        models(&hub, &["gpt-6.3-astra", "gpt-6.4-astra"])?;
        assert!(hub.research_status().reason.unwrap().contains("new models"));
        Ok(())
    }

    #[tokio::test]
    async fn enough_sites_or_every_site_tried() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra"]).await?;
        let four = without(sample(&["GPT-6.3 Astra"]), "tbench.ai");
        let err = hub.save_research("Opus", &four).unwrap_err().to_string();
        assert!(err.contains("Terminal-Bench") && err.contains("LiveBench") && !err.contains("Vals.ai"), "{err}");
        // More pages of one site, a maker's own page or an unknown site don't add up to five.
        for url in ["https://www.vals.ai/benchmarks/gpqa", "https://openai.com/index/astra", "https://my-leaderboard.example/x", "https://huggingface.co/someone/else"] {
            let mut v = four.clone();
            v["scores"].as_array_mut().unwrap().push(json!({ "model": "GPT-6.3 Astra", "benchmark": "x", "score": 1, "date": "2026-12-01", "url": url }));
            assert!(hub.save_research("Opus", &v).is_err(), "{url}");
        }
        // Nor does a site that only has models the owner can't use.
        let mut v = four.clone();
        v["scores"].as_array_mut().unwrap().push(json!({ "model": "Other 9", "benchmark": "x", "score": 1, "date": "2026-12-01", "url": "https://livebench.ai/" }));
        assert!(hub.save_research("Opus", &v).is_err());
        // One line can't skip several sites.
        let mut v = four.clone();
        v["skipped_sites"] = json!([{ "site": "Terminal-Bench, LiveBench, Scale Labs", "reason": "down" }]);
        assert!(hub.save_research("Opus", &v).is_err());
        // The others were down: it goes on, and is done again after a day.
        let mut v = four;
        v["skipped_sites"] = json!([{ "site": "Terminal-Bench", "reason": "down" }, { "site": "livebench", "reason": "none of these models" }, { "site": "Scale Labs (SEAL)", "reason": "down" }]);
        assert!(hub.save_research("Opus", &v)?.contains("only 4 sites"));
        let st = hub.research_status();
        assert!(!st.needed && st.reuse_days == 1);
        let note = hub.research_note().unwrap();
        assert!(note.contains("- Terminal-Bench: down") && note.contains("Reused for a day"), "{note}");
        aged(&hub, 2)?;
        assert!(hub.research_status().needed);
        Ok(())
    }

    #[tokio::test]
    async fn every_score_needs_its_number_date_and_link() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra", "gpt-6.2-sol"]).await?;
        let good = sample(&["GPT-6.3 Astra", "gpt-6.2-sol"]);
        for (field, bad) in [("score", "high"), ("date", "last week"), ("date", "2999-01-01"), ("url", "vals.ai"), ("url", "http://www.vals.ai/x"), ("url", "https://vals.ai.example/x"), ("model", "")] {
            let mut v = good.clone();
            // Both of the site's rows, so the site itself is lost with a wrong host.
            for i in [0, 5] {
                v["scores"][i][field] = json!(bad);
            }
            assert!(hub.save_research("Opus", &v).is_err(), "{field}: {bad}");
        }
        let mut one = sample(&["GPT-6.3 Astra"]);
        assert!(hub.save_research("Opus", &one).unwrap_err().to_string().contains("no score for gpt-6.2-sol"));
        one["models_without_scores"] = json!(["GPT-6.2 Sol"]);
        hub.save_research("Opus", &one)?;
        hub.save_research("Opus", &good)?;
        let note = hub.research_note().unwrap();
        assert!(note.contains("| GPT-6.3 Astra | Coding | 62.1% | 2026-12-01 | [Vals.ai](https://www.vals.ai/benchmarks/vals_index) |"), "{note}");
        Ok(())
    }

    #[tokio::test]
    async fn artificial_analysis_counts_only_with_the_owners_key() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra"]).await?;
        let mut v = without(sample(&["GPT-6.3 Astra"]), "tbench.ai");
        v["scores"].as_array_mut().unwrap().push(json!({ "model": "GPT-6.3 Astra", "benchmark": "Coding", "score": 81.2, "date": "2026-12-01", "url": "https://artificialanalysis.ai/models/gpt-6-3-astra" }));
        assert!(hub.research_brief().contains("Don't open artificialanalysis.ai"));
        assert!(hub.save_research("Opus", &v).unwrap_err().to_string().contains("automated reading"));
        hub.set_aa_key("k")?;
        assert!(hub.save_research("Opus", &v).is_err(), "a key that has fetched nothing doesn't count");
        let score = json!({ "model": "GPT-6.3 Astra", "benchmark": "Coding", "value": 81.2, "source": crate::scores::SRC_AA });
        hub.store().set_setting("model_scores", &json!({ "fetchedAt": Utc::now().to_rfc3339(), "scores": [score], "problems": [] }).to_string())?;
        hub.save_research("Opus", &v)?;
        assert!(hub.research_note().unwrap().contains(crate::scores::AA_CREDIT));
        // Taking the key away takes the numbers away.
        hub.set_aa_key("")?;
        assert!(!hub.has_aa_scores() && !hub.scores_note().contains("81.2"));
        assert!(hub.research_status().sites == 4 && !hub.research_note().unwrap().contains("artificialanalysis.ai"));
        Ok(())
    }

    #[tokio::test]
    async fn an_outage_of_every_site_never_blocks_but_known_scores_are_used() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra"]).await?;
        let mut v = sample(&[]);
        v["models_without_scores"] = json!(["GPT-6.3 Astra"]);
        assert!(hub.save_research("Opus", &v).is_err());
        v["skipped_sites"] = SITES.iter().map(|s| json!({ "site": s.name, "reason": "down" })).collect();
        hub.save_research("Opus", &v)?;
        assert!(hub.need_research().is_ok());
        // Not when the app itself has scores from one of them.
        let score = json!({ "model": "GPT-6.3 Astra", "benchmark": "Vals Index", "value": 71.7, "source": crate::scores::SRC_VALS });
        hub.store().set_setting("model_scores", &json!({ "fetchedAt": Utc::now().to_rfc3339(), "scores": [score], "problems": [] }).to_string())?;
        assert!(hub.save_research("Opus", &v).unwrap_err().to_string().contains("already has Vals.ai scores"));
        Ok(())
    }

    #[tokio::test]
    async fn a_model_listed_without_a_version_can_be_named() -> Result<()> {
        let hub = hub_with(&[]).await?;
        hub.store().set_setting("model_catalog", &json!({ "claudeCode": [{ "id": "claude-opus-5-5", "label": "Opus" }] }).to_string())?;
        hub.save_research("Opus", &sample(&["Opus"]))?;
        hub.save_research("Opus", &sample(&["Claude Opus 5.5"]))?;
        Ok(())
    }

    #[tokio::test]
    async fn several_models_in_one_entry_are_read() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra", "gpt-6-sol", "gpt-5.6-luna", "qwen3:1.7b"]).await?;
        let mut v = sample(&["GPT-6.3 Astra"]);
        v["models_without_scores"] = json!(["GPT-5.6 Luna; GPT-6 Sol; Mystery 9; qwen3:1.7b local."]);
        hub.save_research("Luna", &v)?;
        for all in ["gpt-5.6-luna (Codex); gpt-6-sol (Codex); qwen3:1.7b (Ollama)", "GPT-5.6 Luna (none, tried two), GPT-6 Sol (none) and qwen3:1.7b", "GPT-5.6 Luna · GPT-6 Sol · qwen3:1.7b"] {
            v["models_without_scores"] = json!([all]);
            hub.save_research("Luna", &v).unwrap_or_else(|e| panic!("{all}: {e}"));
        }
        v["models_without_scores"] = json!(["GPT-5.6 Luna; Mystery 9"]);
        let err = hub.save_research("Luna", &v).unwrap_err().to_string();
        assert!(err.contains("\"Mystery 9\"") && err.contains("no score for gpt-6-sol") && !err.contains("luna."), "{err}");
        Ok(())
    }

    #[tokio::test]
    async fn research_that_keeps_being_refused_doesnt_hold_up_the_work() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra", "gpt-6-sol"]).await?;
        let lead = Id::new_v4();
        // No link the app would open: this test stays off the web.
        let v = json!({ "text": "short", "scores": [
            { "model": "GPT-6.3 Astra", "benchmark": "Coding", "score": "62%", "date": "2026-12-01", "url": "https://openai.com/index/astra" },
            { "model": "GPT-6.3 Astra", "benchmark": "Coding", "score": "99%", "date": "2026-12-01", "url": "https://arena.ai/x" },
        ] });
        for _ in 0..MAX_REFUSALS {
            assert!(hub.save_lead_research(lead, "Luna", &v).await.is_err());
        }
        assert!(hub.save_lead_research(Id::new_v4(), "Other", &v).await.is_err(), "counted per lead");
        assert!(hub.need_research().is_err());
        assert!(hub.save_lead_research(lead, "Luna", &v).await?.contains("split_work"));
        let st = hub.research_status();
        assert!(hub.need_research().is_ok() && st.reuse_days == 1);
        let note = hub.research_note().unwrap();
        assert!(note.contains("62%") && !note.contains("99%"), "{note}");
        assert!(note.contains("- Vals.ai: no scores given") && note.contains("## Scores left out") && note.contains("gpt-6-sol") && note.contains("it has gaps"), "{note}");
        aged(&hub, 2)?;
        assert!(hub.research_status().reason.unwrap().contains("gaps"));
        assert!(hub.save_lead_research(lead, "Luna", &v).await.is_err(), "it starts strict again");
        // Good research, and the owner's words, are never swapped for gaps.
        hub.save_research("Opus", &sample(&["GPT-6.3 Astra", "gpt-6-sol"]))?;
        hub.save_research_text("Mine")?;
        for _ in 0..MAX_REFUSALS + 2 {
            assert!(hub.save_lead_research(lead, "Luna", &json!({})).await.is_err());
        }
        aged(&hub, 8)?;
        hub.save_lead_research(lead, "Luna", &json!({})).await?;
        assert!(hub.research_text() == "Mine" && hub.need_research().is_ok());
        Ok(())
    }

    #[test]
    fn link_checks_send_only_the_page() {
        assert_eq!(page_of("https://www.vals.ai/benchmarks/gpqa?note=secret#x").as_deref(), Some("https://www.vals.ai/benchmarks/gpqa"));
        let usable = BTreeMap::new();
        let mut v = sample(&["GPT-6.3 Astra"]);
        v["scores"][0]["url"] = json!("https://me:secret@www.vals.ai/benchmarks");
        assert!(check(&v, &usable, Have::default(), false).is_err());
    }

    #[test]
    fn sites_whose_terms_forbid_it_are_off_limits() {
        for u in ["https://artificialanalysis.ai/models/x", "https://arena.ai/leaderboard", "https://lmarena.ai/", "https://www.arcprize.org/leaderboard"] {
            assert!(off_limits(u).is_some(), "{u}");
        }
        for u in ["https://notarena.ai/", "https://www.vals.ai/benchmarks", "https://huggingface.co/datasets/lmarena-ai/leaderboard-dataset"] {
            assert!(off_limits(u).is_none(), "{u}");
        }
    }

    #[tokio::test]
    async fn the_owners_text_keeps_the_scores_and_doesnt_stand_in_for_them() -> Result<()> {
        let hub = hub_with(&["gpt-6.3-astra"]).await?;
        assert!(hub.save_research_text("I like Astra")?.contains("adds current scores"));
        assert!(hub.research_status().needed && hub.research_note().unwrap().contains("I like Astra"));
        hub.save_research("Opus", &sample(&["GPT-6.3 Astra"]))?;
        aged(&hub, 6)?;
        hub.save_research_text("Mine")?;
        let s = hub.saved_research().unwrap();
        assert!(hub.research_note().unwrap().contains("by: Opus (text edited by the owner)"));
        assert!(s.text == "Mine" && s.scores.len() == 5 && !hub.research_status().needed);
        aged(&hub, 8)?;
        hub.save_research_text("Mine again")?;
        assert!(hub.research_brief().contains("keep what they say"));
        assert!(hub.research_status().needed, "an edit doesn't make old scores new");
        // Research from an older version of the app: text only.
        hub.store().set_setting(KEY, &json!({ "researchedAt": Utc::now().to_rfc3339(), "by": "Opus", "models": [], "text": "old" }).to_string())?;
        assert!(hub.research_status().needed && hub.research_text() == "old");
        Ok(())
    }
}
