//! Model scores: once a day the hub fetches benchmark scores from free,
//! independent sources and writes them into a "Model scores" note in every
//! project's vault. Leads read it before they split the work, so they pick a
//! model for each part from current numbers rather than from what they
//! remember from training.
//!
//! - Artificial Analysis: its free data API (needs a free key, kept in the
//!   Mac's Keychain). Independent.
//! - Vals.ai: its public benchmark pages. Independent.
//! - Checked by the team: numbers a lead confirmed on a source page (for
//!   example after the owner adds a screenshot of a vendor's chart). Numbers
//!   a company reports about its own model are marked self-reported.
//!
//! Only models the owner can use are listed: the ones the signed-in agent
//! CLIs (Claude Code, Codex, Antigravity, Grok Build) offer, as read by `models.rs`.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use crate::hub::{Hub, HubEvent};
use crate::models::Catalog;
use crate::vault::Vault;

/// The note's file name at the vault root.
pub const NOTE: &str = "Model scores.md";
/// How often the scores are fetched again.
pub const MAX_AGE_HOURS: i64 = 24;

const CACHE_KEY: &str = "model_scores";
const CHECKED_KEY: &str = "model_scores_checked";
pub(crate) const AA_KEY: &str = "aa_api_key";
const AA_URL: &str = "https://artificialanalysis.ai/api/v2/language/models/free";
const AA_PAGES: u32 = 10;
const VALS: &str = "https://www.vals.ai";
/// Vals benchmarks to read, by the start of their page name (names carry a
/// version, like terminal-bench-4-1, so the newest is found on the index).
const VALS_PAGES: [&str; 9] = [
    "vals_index",
    "terminal-bench-",
    "swebench",
    "vibe-code-",
    "programbench",
    "gpqa",
    "mmmu",
    "finance_index",
    "legal_index",
];
/// Checked scores are dropped after this many days.
const CHECKED_DAYS: i64 = 60;

pub const SRC_AA: &str = "Artificial Analysis";
pub const SRC_VALS: &str = "Vals.ai";
/// Shown wherever Artificial Analysis's numbers are, as its terms ask.
pub const AA_CREDIT: &str = "Source: Artificial Analysis ([artificialanalysis.ai](https://artificialanalysis.ai)). Fetched with the owner's own key for their own use. \
Don't publish these scores or pass them on in a table; when you quote one, add \"Source: Artificial Analysis (artificialanalysis.ai)\".";
/// How the app introduces itself to the sites it reads.
pub(crate) const AGENT: &str = "Exarca-Agents/0.1 (daily model scores)";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    /// The model's name as the source gives it ("Claude Opus 5.5 (Max)").
    pub model: String,
    pub benchmark: String,
    pub value: f64,
    /// Accuracy in % (Vals, most vendor charts) rather than a 0-100 index.
    #[serde(default)]
    pub percent: bool,
    /// Artificial Analysis, Vals.ai, or the site a checked number came from.
    pub source: String,
    #[serde(default)]
    pub url: String,
    /// Reported by the company that makes the model.
    #[serde(default)]
    pub self_reported: bool,
    /// Who checked it and when (checked scores only).
    #[serde(default)]
    pub checked: String,
    #[serde(default)]
    pub date: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cache {
    fetched_at: String,
    scores: Vec<Score>,
    problems: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoresStatus {
    pub fetched_at: Option<String>,
    pub has_aa_key: bool,
    pub problems: Vec<String>,
    /// Models you can use that have at least one score.
    pub scored_models: usize,
    /// Models you can use, from the agents' own model lists.
    pub usable_models: usize,
}

// ------------------------------------------------------------ model names

const VENDOR_WORDS: [&str; 10] = ["claude", "gpt", "chatgpt", "gemini", "openai", "anthropic", "google", "models", "xai", "spacexsi"];

/// A key that matches the same model across sources: "Claude Opus 5.5",
/// "claude-opus-5-5", "anthropic_claude-opus-5-5" and "Opus 5.5 (Max)" all
/// give "opus@5.5". Efforts in brackets, dates and vendor words are left out.
/// None when the name has no version (an alias like "opus").
pub fn model_key(name: &str) -> Option<String> {
    let mut s = name.split(" · ").next().unwrap_or(name).trim().trim_end_matches("[1m]").to_owned();
    // Drop "(Max effort)" and the like.
    while let (Some(a), Some(b)) = (s.find('('), s.find(')')) {
        if b < a {
            break;
        }
        s.replace_range(a..=b, " ");
    }
    // Vals page names start with the vendor: "openai_gpt-6.3-astra".
    if let Some((a, b)) = s.split_once('_') {
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphabetic()) && !b.is_empty() {
            s = b.to_owned();
        }
    }
    let mut words = vec![];
    let mut version: Vec<u32> = vec![];
    let mut vendor = false;
    for t in s.split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '/').filter(|t| !t.is_empty()) {
        let parts: Vec<&str> = t.split('.').collect();
        if parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            if t.len() >= 6 {
                continue; // a date like 20261211
            }
            version.extend(parts.iter().filter_map(|p| p.parse::<u32>().ok()));
            continue;
        }
        let w = t.to_lowercase();
        if VENDOR_WORDS.contains(&w.as_str()) {
            vendor = true;
            continue;
        }
        words.push(w);
    }
    if words.is_empty() {
        return None;
    }
    // Some lines have dropped version numbers ("Gemini Helium"): a vendor
    // name plus one model word is still a model. Bare aliases ("opus") and
    // product names ("gemini-pro-orchestrator") are not.
    if version.is_empty() {
        return (vendor && words.len() == 1).then(|| words[0].clone());
    }
    Some(format!("{}@{}", words.join("-"), version.iter().map(u32::to_string).collect::<Vec<_>>().join(".")))
}

/// A model you can use: its name and the agents that offer it.
#[derive(Debug, Clone, PartialEq)]
pub struct Usable {
    pub name: String,
    pub via: BTreeSet<String>,
}

/// Every model the signed-in CLIs list, by `model_key`.
pub fn usable_models(cat: &Catalog) -> BTreeMap<String, Usable> {
    let mut out: BTreeMap<String, Usable> = BTreeMap::new();
    // The agents' own CLIs first, so their names are the ones shown.
    let rank = |k: &str| ["claudeCode", "codex", "antigravity", "grok"].iter().position(|x| *x == k).unwrap_or(9);
    let mut kinds: Vec<(&String, &Vec<crate::models::ModelChoice>)> = cat.iter().collect();
    kinds.sort_by_key(|(k, _)| (rank(k), k.to_string()));
    for (kind, list) in kinds {
        let via = match kind.as_str() {
            "claudeCode" => "Claude Code",
            "codex" => "Codex",
            "antigravity" => "Antigravity",
            "grok" => "Grok Build",
            other => other,
        };
        for m in list {
            let label = m.label.split(" · ").next().unwrap_or(&m.label).trim();
            let Some(key) = model_key(label).or_else(|| model_key(&m.id)) else { continue };
            let e = out.entry(key).or_insert_with(|| Usable { name: label.to_owned(), via: BTreeSet::new() });
            e.via.insert(via.to_owned());
        }
    }
    out
}

/// Sites where a company publishes numbers about its own models.
fn vendor_of(model: &str) -> &'static [&'static str] {
    let m = model.to_lowercase();
    if ["claude", "opus", "sonnet", "haiku", "fable"].iter().any(|w| m.contains(w)) {
        &["anthropic.com", "claude.com", "claude.ai"]
    } else if ["gpt", "openai", "codex", "astra", "sol", "luna", "terra"].iter().any(|w| m.contains(w)) {
        &["openai.com", "chatgpt.com"]
    } else if ["gemini", "gemma", "neon", "titanium", "hydrogen", "helium", "carbon", "argon"].iter().any(|w| m.contains(w)) {
        &["google", "deepmind", "blog.google"]
    } else if m.contains("grok") {
        &["x.ai", "grok.com", "spacexsi.com"]
    } else {
        &[]
    }
}

pub(crate) fn host(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default().to_lowercase()
}

/// True when the number comes from the model's own maker's site.
pub fn is_vendor_source(model: &str, url: &str) -> bool {
    let h = host(url);
    !h.is_empty() && vendor_of(model).iter().any(|v| h.contains(v))
}

// ------------------------------------------------------ Artificial Analysis

fn label_of(key: &str) -> String {
    let k = key.trim_start_matches("artificial_analysis_").trim_end_matches("_index");
    let mut s = k.replace('_', " ");
    if let Some(c) = s.get(0..1) {
        s.replace_range(0..1, &c.to_uppercase());
    }
    s
}

/// Scores from one page of the free Artificial Analysis feed.
pub fn parse_aa(body: &Value, date: &str) -> Vec<Score> {
    let mut out = vec![];
    for m in body.get("data").and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = m.get("name").and_then(Value::as_str) else { continue };
        let slug = m.get("slug").and_then(Value::as_str).unwrap_or_default();
        let url = if slug.is_empty() { "https://artificialanalysis.ai/".to_owned() } else { format!("https://artificialanalysis.ai/models/{slug}") };
        let push = |out: &mut Vec<Score>, bench: String, v: f64| {
            out.push(Score {
                model: name.to_owned(),
                benchmark: bench,
                value: v,
                percent: false,
                source: SRC_AA.into(),
                url: url.clone(),
                self_reported: false,
                checked: String::new(),
                date: date.to_owned(),
            })
        };
        if let Some(ev) = m.get("evaluations").and_then(Value::as_object) {
            for (k, v) in ev {
                if let Some(v) = v.as_f64() {
                    push(&mut out, label_of(k), v);
                }
            }
        }
        if let Some(p) = m.get("pricing").and_then(Value::as_object) {
            for (k, v) in p {
                let Some(v) = v.as_f64() else { continue };
                if k.contains("cache") || k.contains("blended") {
                    continue;
                }
                if k.contains("input") {
                    push(&mut out, "$ per 1M input".into(), v);
                } else if k.contains("output") {
                    push(&mut out, "$ per 1M output".into(), v);
                }
            }
        }
        if let Some(v) = m.pointer("/performance_v3/mean_output_tokens_per_second").and_then(Value::as_f64) {
            push(&mut out, "Tokens/s".into(), v);
        }
    }
    out
}

async fn fetch_aa(http: &reqwest::Client, key: &str, date: &str) -> Result<Vec<Score>> {
    let mut out = vec![];
    for page in 1..=AA_PAGES {
        let resp = http
            .get(AA_URL)
            .query(&[("page", page)])
            .header("x-api-key", key)
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        match resp.status().as_u16() {
            200 => {}
            401 | 403 => bail!("the key was refused; check it in ⚙ under Model scores"),
            429 => bail!("too many requests today; trying again tomorrow"),
            s => bail!("answered {s}"),
        }
        let body: Value = resp.json().await?;
        out.extend(parse_aa(&body, date));
        if !body.pointer("/pagination/has_more").and_then(Value::as_bool).unwrap_or(false) {
            break;
        }
    }
    if out.is_empty() {
        bail!("no models in the answer");
    }
    Ok(out)
}

// ------------------------------------------------------------------ Vals.ai

fn decode(s: &str) -> String {
    s.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode(out.split_whitespace().collect::<Vec<_>>().join(" ").trim())
}

fn percent(s: &str) -> Option<f64> {
    s.trim().strip_suffix('%')?.trim().parse().ok()
}

/// A Vals benchmark page: its title and (model, accuracy %) for every row
/// of its results table, or of its chart when it has no table.
pub fn parse_vals(html: &str) -> (Option<String>, Vec<(String, f64)>) {
    let title = html.find("<h1").and_then(|i| {
        let rest = &html[i..];
        let end = rest.find("</h1>")?;
        let t = strip_tags(&rest[..end + 5]);
        (!t.is_empty()).then_some(t)
    });
    let mut rows: Vec<(String, f64)> = vec![];
    let mut seen = BTreeSet::new();
    // Table rows: <th scope="row"><a href="/models/…">Name</a></th> … <td>62.12%</td>
    for part in html.split("<th scope=\"row\"").skip(1) {
        let row = part.split("</tr>").next().unwrap_or(part);
        let Some(th_end) = row.find("</th>") else { continue };
        let name = strip_tags(&format!("<x{}", &row[..th_end]));
        let value = row[th_end..].split("<td").skip(1).find_map(|td| {
            let inner = td.split_once('>')?.1.split("</td>").next()?;
            percent(&strip_tags(inner))
        });
        if let Some(v) = value {
            if !name.is_empty() && seen.insert(name.clone()) {
                rows.push((name, v));
            }
        }
    }
    // Chart bars: aria-label="Name — 71.74% accuracy"
    if rows.is_empty() {
        for part in html.split("aria-label=\"").skip(1) {
            let Some(label) = part.split('"').next() else { continue };
            let Some(label) = label.strip_suffix(" accuracy") else { continue };
            let Some((name, v)) = label.rsplit_once(" — ") else { continue };
            let (name, Some(v)) = (decode(name.trim()), percent(v)) else { continue };
            if seen.insert(name.clone()) {
                rows.push((name, v));
            }
        }
    }
    (title, rows)
}

/// The newest page for each benchmark in `VALS_PAGES`, from the index.
pub fn vals_pages(index_html: &str) -> Vec<String> {
    let links: Vec<&str> = index_html
        .split("href=\"/benchmarks/")
        .skip(1)
        .filter_map(|s| s.split(['"', '#', '?']).next())
        .filter(|s| !s.is_empty() && !s.contains('/'))
        .collect();
    let mut out = vec![];
    for want in VALS_PAGES {
        let hit = links
            .iter()
            .find(|l| **l == want)
            .or_else(|| links.iter().find(|l| l.starts_with(want) && !l.contains("science")))
            .or_else(|| links.iter().find(|l| l.starts_with(want)));
        if let Some(h) = hit {
            if !out.contains(&h.to_string()) {
                out.push(h.to_string());
            }
        }
    }
    out
}

async fn get_text(http: &reqwest::Client, url: &str) -> Result<String> {
    let r = http
        .get(url)
        .header("user-agent", AGENT)
        .timeout(Duration::from_secs(30))
        .send()
        .await?;
    if !r.status().is_success() {
        bail!("{url} answered {}", r.status().as_u16());
    }
    Ok(r.text().await?)
}

async fn fetch_vals(http: &reqwest::Client, date: &str) -> Result<(Vec<Score>, Vec<String>)> {
    let index = get_text(http, &format!("{VALS}/benchmarks")).await?;
    let mut pages = vals_pages(&index);
    if pages.is_empty() {
        pages = VALS_PAGES.iter().filter(|p| !p.ends_with('-')).map(|p| p.to_string()).collect();
    }
    let mut out = vec![];
    let mut problems = vec![];
    for page in pages {
        let url = format!("{VALS}/benchmarks/{page}");
        match get_text(http, &url).await {
            Ok(html) => {
                let (title, rows) = parse_vals(&html);
                if rows.is_empty() {
                    problems.push(format!("Vals.ai {page}: no scores found on the page"));
                }
                let bench = title.unwrap_or_else(|| page.replace(['-', '_'], " "));
                for (model, v) in rows {
                    out.push(Score {
                        model,
                        benchmark: bench.clone(),
                        value: v,
                        percent: true,
                        source: SRC_VALS.into(),
                        url: url.clone(),
                        self_reported: false,
                        checked: String::new(),
                        date: date.to_owned(),
                    });
                }
            }
            Err(e) => problems.push(format!("Vals.ai: {e:#}")),
        }
        tokio::time::sleep(Duration::from_millis(500)).await; // be gentle
    }
    if out.is_empty() {
        bail!("no scores found");
    }
    Ok((out, problems))
}

// ----------------------------------------------------------------- the note

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{v:.0}")
    } else if v.abs() < 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.1}")
    }
}

pub(crate) fn cell(s: &str) -> String {
    s.replace('|', "/").replace('\n', " ")
}

/// Render the note from the scores, the models you can use and when the
/// scores were fetched. Pure, so it is easy to test.
pub fn render_note(scores: &[Score], checked: &[Score], usable: &BTreeMap<String, Usable>, fetched_at: Option<&str>, problems: &[String], has_aa_key: bool) -> String {
    let date = fetched_at.unwrap_or("never");
    let mut out = format!(
        "---\ntype: scores\nupdated: {date}\n---\n\n# Model scores\n\n\
         Read this before you split the work or pick a model for a part of it. It lists only models the owner can use \
         with their signed-in plans, with scores from independent benchmarks, fetched once a day. \
         Your own knowledge of models stops at your training date; trust these numbers over it.\n\n\
         Updated: {date}. The hub rewrites this note; don't edit it. To add a number you checked, use add_model_score.\n"
    );
    if usable.is_empty() {
        out.push_str("\nThe agents' model lists haven't been read yet, so no models are listed. They are read when the app starts (Connections).\n");
        return out;
    }
    let keep = |s: &&Score| model_key(&s.model).is_some_and(|k| usable.contains_key(&k));
    let mine: Vec<&Score> = scores.iter().filter(keep).collect();
    let checked_mine: Vec<&Score> = checked.iter().filter(keep).collect();

    out.push_str("\n## Models you can use\n\n");
    let scored: BTreeSet<String> = mine.iter().chain(checked_mine.iter()).filter_map(|s| model_key(&s.model)).collect();
    for (k, u) in usable {
        let tag = if scored.contains(k) { "" } else { " · no scores yet" };
        out.push_str(&format!("- {} · via {}{tag}\n", u.name, u.via.iter().cloned().collect::<Vec<_>>().join(", ")));
    }

    // Artificial Analysis: one row per model variant.
    out.push_str("\n## Artificial Analysis\n\nIndependent. Indexes run 0 to 100, higher is better.\n\n");
    let aa: Vec<&&Score> = mine.iter().filter(|s| s.source == SRC_AA).collect();
    if aa.is_empty() {
        out.push_str(if has_aa_key {
            "No scores for your models in the last update.\n"
        } else {
            "Not fetched: the owner hasn't added a free Artificial Analysis key yet (⚙, Model scores).\n"
        });
    } else {
        let first = ["Intelligence", "Coding", "Agentic"];
        let tail = ["$ per 1M input", "$ per 1M output", "Tokens/s"];
        let mut cols: Vec<String> = first.iter().map(|s| s.to_string()).collect();
        let mut others: BTreeSet<String> = aa.iter().map(|s| s.benchmark.clone()).collect();
        for c in first.iter().chain(tail.iter()) {
            others.remove(*c);
        }
        cols.extend(others);
        cols.extend(tail.iter().map(|s| s.to_string()));
        cols.retain(|c| aa.iter().any(|s| &s.benchmark == c));
        let mut by_model: BTreeMap<String, HashMap<String, f64>> = BTreeMap::new();
        for s in &aa {
            by_model.entry(s.model.clone()).or_default().insert(s.benchmark.clone(), s.value);
        }
        let links: HashMap<&str, &str> = aa.iter().map(|s| (s.model.as_str(), s.url.as_str())).collect();
        let mut rows: Vec<(String, HashMap<String, f64>)> = by_model.into_iter().collect();
        rows.sort_by(|a, b| {
            let v = |m: &HashMap<String, f64>| m.get("Intelligence").copied().unwrap_or(-1.0);
            v(&b.1).partial_cmp(&v(&a.1)).unwrap_or(std::cmp::Ordering::Equal)
        });
        out.push_str(&format!("| Model | {} | Link |\n|---|{}---|\n", cols.join(" | "), "---|".repeat(cols.len())));
        for (m, vals) in rows {
            let cells: Vec<String> = cols.iter().map(|c| vals.get(c).map(|v| fmt_num(*v)).unwrap_or_else(|| "–".into())).collect();
            out.push_str(&format!("| {} | {} | {} |\n", cell(&m), cells.join(" | "), cell(links.get(m.as_str()).unwrap_or(&""))));
        }
        out.push_str(&format!("\n{AA_CREDIT}\n"));
    }

    // Vals.ai: models down, benchmarks across.
    out.push_str("\n## Vals.ai\n\nIndependent. Accuracy in %, higher is better. Source: [Vals.ai benchmarks](https://www.vals.ai/benchmarks).\n\n");
    let vals: Vec<&&Score> = mine.iter().filter(|s| s.source == SRC_VALS).collect();
    if vals.is_empty() {
        out.push_str("No scores for your models in the last update.\n");
    } else {
        let mut cols: Vec<String> = vec![];
        for s in &vals {
            if !cols.contains(&s.benchmark) {
                cols.push(s.benchmark.clone());
            }
        }
        let mut by_model: BTreeMap<String, HashMap<String, f64>> = BTreeMap::new();
        for s in &vals {
            by_model.entry(s.model.clone()).or_default().insert(s.benchmark.clone(), s.value);
        }
        out.push_str(&format!("| Model | {} |\n|---|{}\n", cols.iter().map(|c| cell(c)).collect::<Vec<_>>().join(" | "), "---|".repeat(cols.len())));
        for (m, vals) in by_model {
            let cells: Vec<String> = cols.iter().map(|c| vals.get(c).map(|v| format!("{}%", fmt_num(*v))).unwrap_or_else(|| "–".into())).collect();
            out.push_str(&format!("| {} | {} |\n", cell(&m), cells.join(" | ")));
        }
    }

    out.push_str("\n## Checked by the team\n\nNumbers a lead confirmed on the source page. **Self-reported** means the company that makes the model published it: useful, but not independent, and often chosen to flatter.\n\n");
    if checked_mine.is_empty() {
        out.push_str("None yet.\n");
    } else {
        for s in checked_mine {
            let unit = if s.percent { "%" } else { "" };
            let who = if s.self_reported { "self-reported" } else { "independent" };
            let by = if s.checked.is_empty() { String::new() } else { format!(" · checked {}", s.checked) };
            out.push_str(&format!("- **{}**, {}: {}{unit} · {who} · [{}]({}){by}\n", s.model, s.benchmark, fmt_num(s.value), s.source, s.url));
        }
    }

    out.push_str(
        "\n## How to choose\n\n\
         - Match the score to the part of the work: Coding and coding benchmarks for code, Agentic for long multi-step work, \
         Intelligence for reasoning and research, the Vals Index for general professional work.\n\
         - A gap of a point or two is noise. Then prefer the faster or cheaper model, or the plan with more left (Usage).\n\
         - Give a reason for every pick: name the scores that made you choose that model in the part's why (split_work).\n\
         - To check a benchmark screenshot or post the owner adds, open its source page (the company's model page or blog, \
         vals.ai; not artificialanalysis.ai, arena.ai, lmarena.ai or arcprize.org, whose terms don't allow automated reading). Record what you confirmed with add_model_score; numbers you can't find on a source page stay unconfirmed.\n",
    );
    if !problems.is_empty() {
        out.push_str("\n## Problems on the last update\n\n");
        for p in problems {
            out.push_str(&format!("- {p}\n"));
        }
    }
    out
}

// ---------------------------------------------------------------- the hub

impl Hub {
    fn scores_cache(&self) -> Option<Cache> {
        self.store().get_setting(CACHE_KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
    }

    fn checked_scores(&self) -> Vec<Score> {
        let mut all: Vec<Score> = self.store().get_setting(CHECKED_KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        // Saved before sites that forbid automated reading were refused.
        all.retain(|s| crate::research::off_limits(&s.url).is_none());
        all
    }

    pub fn has_aa_key(&self) -> bool {
        self.has_key(AA_KEY)
    }

    /// Save (or clear, with an empty key) the free Artificial Analysis key.
    /// It stays on this computer (see `keys.rs`), never in a project.
    /// Clearing it also drops the numbers fetched with it.
    pub fn set_aa_key(&self, key: &str) -> Result<()> {
        self.save_key(AA_KEY, key)?;
        if key.trim().is_empty() {
            if let Some(mut c) = self.scores_cache() {
                c.scores.retain(|s| s.source != SRC_AA);
                self.store().set_setting(CACHE_KEY, &serde_json::to_string(&c)?)?;
            }
            self.write_all_scores_notes();
            self.drop_aa_research()?;
        }
        Ok(())
    }

    /// The owner's own key has brought in Artificial Analysis scores.
    pub(crate) fn has_aa_scores(&self) -> bool {
        self.has_aa_key() && self.scores_cache().is_some_and(|c| c.scores.iter().any(|s| s.source == SRC_AA))
    }

    /// The daily fetch has Vals.ai scores for a model the owner can use.
    pub(crate) fn has_vals_scores(&self) -> bool {
        let usable = usable_models(&self.model_catalog());
        self.scores_cache().is_some_and(|c| c.scores.iter().any(|s| s.source == SRC_VALS && model_key(&s.model).is_some_and(|k| usable.contains_key(&k))))
    }

    pub fn scores_status(&self) -> ScoresStatus {
        let cache = self.scores_cache().unwrap_or_default();
        let usable = usable_models(&self.model_catalog());
        let scored: BTreeSet<String> = cache
            .scores
            .iter()
            .chain(self.checked_scores().iter())
            .filter_map(|s| model_key(&s.model))
            .filter(|k| usable.contains_key(k))
            .collect();
        ScoresStatus {
            fetched_at: (!cache.fetched_at.is_empty()).then_some(cache.fetched_at),
            has_aa_key: self.has_aa_key(),
            problems: cache.problems,
            scored_models: scored.len(),
            usable_models: usable.len(),
        }
    }

    fn scores_stale(&self) -> bool {
        let Some(c) = self.scores_cache() else { return true };
        chrono::DateTime::parse_from_rfc3339(&c.fetched_at)
            .map(|t| chrono::Utc::now().signed_duration_since(t) > chrono::Duration::hours(MAX_AGE_HOURS))
            .unwrap_or(true)
    }

    /// The note's text as it stands now.
    pub fn scores_note(&self) -> String {
        let cache = self.scores_cache();
        let usable = usable_models(&self.model_catalog());
        let fetched = cache.as_ref().map(|c| c.fetched_at.clone()).filter(|s| !s.is_empty()).and_then(|s| {
            chrono::DateTime::parse_from_rfc3339(&s).ok().map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        });
        let (scores, problems) = cache.map(|c| (c.scores, c.problems)).unwrap_or_default();
        render_note(&scores, &self.checked_scores(), &usable, fetched.as_deref(), &problems, self.has_aa_key())
    }

    /// Write the note into one project's vault (best effort).
    pub(crate) fn write_scores_note(&self, project: &crate::model::Project, text: &str) {
        let v = Vault::for_project(project);
        if v.ensure().is_err() {
            return;
        }
        let path = v.root().join(NOTE);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            if let Err(e) = std::fs::write(&path, text) {
                tracing::warn!("couldn't write the model scores note: {e}");
            }
        }
    }

    fn write_all_scores_notes(&self) {
        let text = self.scores_note();
        for p in self.list_projects().unwrap_or_default() {
            if !p.settings.archived {
                self.write_scores_note(&p, &text);
            }
        }
    }

    /// Fetch every source again and rewrite the notes. A source that fails
    /// keeps its last numbers, and the problem is listed in the note.
    pub async fn refresh_scores(self: &Arc<Self>) -> ScoresStatus {
        let now = chrono::Utc::now();
        let date = now.format("%Y-%m-%d").to_string();
        let old = self.scores_cache().unwrap_or_default();
        let mut scores = vec![];
        let mut problems = vec![];
        let keep_old = |src: &str, scores: &mut Vec<Score>| scores.extend(old.scores.iter().filter(|s| s.source == src).cloned());
        match self.key(AA_KEY) {
            Ok(Some(key)) => match fetch_aa(&self.http, &key, &date).await {
                Ok(s) => scores.extend(s),
                Err(e) => {
                    problems.push(format!("Artificial Analysis: {e:#}. Showing the last numbers fetched."));
                    keep_old(SRC_AA, &mut scores);
                }
            },
            Ok(None) => {}
            Err(e) => {
                problems.push(format!("Artificial Analysis: {e:#}. Showing the last numbers fetched."));
                keep_old(SRC_AA, &mut scores);
            }
        }
        match fetch_vals(&self.http, &date).await {
            Ok((s, p)) => {
                scores.extend(s);
                problems.extend(p);
            }
            Err(e) => {
                problems.push(format!("Vals.ai: {e:#}. Showing the last numbers fetched."));
                keep_old(SRC_VALS, &mut scores);
            }
        }
        // The owner may have removed their key while this was fetching.
        if !self.has_aa_key() {
            scores.retain(|s| s.source != SRC_AA);
        }
        let cache = Cache { fetched_at: now.to_rfc3339(), scores, problems };
        let _ = self.store().set_setting(CACHE_KEY, &serde_json::to_string(&cache).unwrap_or_default());
        self.write_all_scores_notes();
        self.emit(HubEvent::Changed { project_id: None });
        self.scores_status()
    }

    /// Once a day: fetch the scores when the last fetch is a day old.
    pub(crate) fn keep_scores_fresh(self: &Arc<Self>) {
        let hub = self.clone();
        tokio::spawn(async move {
            loop {
                if hub.scores_stale() {
                    hub.refresh_scores().await;
                } else {
                    hub.write_all_scores_notes();
                }
                tokio::time::sleep(Duration::from_secs(60 * 60)).await;
            }
        });
    }

    /// A lead confirmed a number on its source page.
    pub(crate) fn add_checked_score(&self, by: &str, args: &Value) -> Result<String> {
        let arg = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let (model, benchmark, url) = (arg("model"), arg("benchmark"), arg("source_url"));
        if model.is_empty() || benchmark.is_empty() {
            bail!("model and benchmark are needed");
        }
        if !url.starts_with("https://") && !url.starts_with("http://") {
            bail!("source_url must be the page where you saw the number (https://…)");
        }
        if let Some(why) = crate::research::off_limits(&url) {
            bail!("{why}");
        }
        let value = args
            .get("score")
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().trim_end_matches('%').trim().parse().ok())))
            .ok_or_else(|| anyhow!("score must be a number"))?;
        let usable = usable_models(&self.model_catalog());
        let key = model_key(&model).ok_or_else(|| anyhow!("give the model's full name with its version, like \"Gemini 4 Neon\""))?;
        if !usable.contains_key(&key) {
            bail!("the owner can't use {model} with their plans, so it stays off the scores note");
        }
        let self_reported = args.get("self_reported").and_then(Value::as_bool).unwrap_or(false) || is_vendor_source(&model, &url);
        let percent = args.get("percent").and_then(Value::as_bool).unwrap_or(true);
        let s = Score {
            model: usable[&key].name.clone(),
            benchmark,
            value,
            percent,
            source: host(&url).trim_start_matches("www.").to_owned(),
            url: url.clone(),
            self_reported,
            checked: format!("{} by {by}", chrono::Local::now().format("%Y-%m-%d")),
            date: chrono::Utc::now().format("%Y-%m-%d").to_string(),
        };
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(CHECKED_DAYS)).format("%Y-%m-%d").to_string();
        let mut all = self.checked_scores();
        all.retain(|o| o.date >= cutoff && !(model_key(&o.model) == Some(key.clone()) && o.benchmark.eq_ignore_ascii_case(&s.benchmark) && o.source == s.source));
        all.push(s.clone());
        self.store().set_setting(CHECKED_KEY, &serde_json::to_string(&all)?)?;
        self.write_all_scores_notes();
        Ok(format!(
            "Saved to Model scores under Checked by the team{}.",
            if self_reported { ", marked self-reported" } else { "" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ModelChoice;

    fn cat() -> Catalog {
        let m = |id: &str, label: &str| ModelChoice { id: id.into(), label: label.into() };
        let mut c = Catalog::new();
        c.insert("claudeCode".into(), vec![m("opus", "Opus 5.5 · Most capable for complex work"), m("haiku", "Haiku 5.5 · Fastest"), m("claude-fable-5-2", "Fable 5.2")]);
        c.insert("codex".into(), vec![m("gpt-6.3-astra", "GPT-6.3 Astra"), m("gpt-6.2-sol", "gpt-6.2-sol")]);
        c.insert("antigravity".into(), vec![m("gemini-4-neon", "Gemini 4 Neon"), m("claude-opus-5-5", "Claude Opus 5.5 (Thinking)")]);
        c
    }

    #[test]
    fn names_match_across_sources() {
        assert_eq!(model_key("Claude Opus 5.5").as_deref(), Some("opus@5.5"));
        assert_eq!(model_key("claude-opus-5-5").as_deref(), Some("opus@5.5"));
        assert_eq!(model_key("anthropic_claude-opus-5-5").as_deref(), Some("opus@5.5"));
        assert_eq!(model_key("Opus 5.5 · Most capable").as_deref(), Some("opus@5.5"));
        assert_eq!(model_key("Claude Opus 5.5 (Adaptive Reasoning, Max Effort)").as_deref(), Some("opus@5.5"));
        assert_eq!(model_key("GPT-6.3 Astra").as_deref(), Some("astra@6.3"));
        assert_eq!(model_key("openai_gpt-6.3-astra").as_deref(), Some("astra@6.3"));
        assert_eq!(model_key("gemini-4-neon").as_deref(), Some("neon@4"));
        assert_eq!(model_key("claude-haiku-4-5-20251001").as_deref(), Some("haiku@4.5"));
        assert_eq!(model_key("opus"), None, "aliases have no version");
        assert_eq!(model_key("Gemini Helium").as_deref(), Some("helium"));
        assert_eq!(model_key("gemini-helium").as_deref(), model_key("Gemini Helium").as_deref());
        assert_eq!(model_key("gemini-pro-orchestrator"), None);
        assert_ne!(model_key("Gemini 4 Titanium"), model_key("Gemini 4 Neon"));
    }

    #[test]
    fn only_models_you_can_use() {
        let u = usable_models(&cat());
        assert_eq!(u["opus@5.5"].via.iter().cloned().collect::<Vec<_>>(), vec!["Antigravity", "Claude Code"]);
        assert_eq!(u["opus@5.5"].name, "Opus 5.5");
        assert!(u.contains_key("astra@6.3") && u.contains_key("neon@4") && u.contains_key("fable@5.2"));
        assert!(!u.keys().any(|k| k.contains("titanium")));

        let s = |m: &str, b: &str, v: f64, src: &str| Score {
            model: m.into(),
            benchmark: b.into(),
            value: v,
            percent: src == SRC_VALS,
            source: src.into(),
            url: "https://example.com".into(),
            self_reported: false,
            checked: String::new(),
            date: "2026-12-18".into(),
        };
        let scores = vec![
            s("GPT-6.3 Astra", "Intelligence", 78.0, SRC_AA),
            s("GPT-6.3 Astra", "Coding", 81.2, SRC_AA),
            s("Gemini 4 Titanium", "Intelligence", 80.0, SRC_AA),
            s("Claude Opus 5.5 (Max)", "Intelligence", 75.0, SRC_AA),
            s("Claude Opus 5.5", "Terminal-Bench 4.1", 62.12, SRC_VALS),
            s("Gemini 4 Titanium", "Terminal-Bench 4.1", 70.0, SRC_VALS),
        ];
        let mut checked = s("Gemini 4 Neon", "CyberGym", 61.0, "deepmind.google");
        checked.self_reported = true;
        checked.percent = true;
        let note = render_note(&scores, &[checked], &u, Some("2026-12-18 09:00"), &["Vals.ai gpqa: no scores found on the page".into()], true);
        assert!(note.contains("| GPT-6.3 Astra | 78 | 81.2 |"), "{note}");
        assert!(note.contains("Claude Opus 5.5 (Max)"));
        assert!(note.contains("| Claude Opus 5.5 | 62.1% |"), "{note}");
        assert!(!note.contains("Titanium"), "models you can't use stay off: {note}");
        assert!(note.contains("**Gemini 4 Neon**, CyberGym: 61% · self-reported"));
        assert!(note.contains("- Haiku 5.5 · via Claude Code · no scores yet"));
        assert!(note.contains("Problems on the last update"));
        assert!(note.find("78").unwrap() < note.find("75").unwrap(), "sorted by Intelligence");

        let vals_only: Vec<Score> = scores.iter().filter(|s| s.source == SRC_VALS).cloned().collect();
        let none = render_note(&vals_only, &[], &u, None, &[], false);
        assert!(none.contains("hasn't added a free Artificial Analysis key"));
        let empty = render_note(&scores, &[], &BTreeMap::new(), None, &[], true);
        assert!(empty.contains("haven't been read yet") && !empty.contains("Astra"));
    }

    #[test]
    fn reads_artificial_analysis() {
        let body = serde_json::json!({
            "tier": "free",
            "pagination": { "page": 1, "page_size": 200, "total_pages": 1, "has_more": false },
            "data": [{
                "id": "x", "name": "GPT-6.3 Astra (high)", "slug": "gpt-6-3-astra",
                "model_creator": { "id": "openai", "name": "OpenAI" },
                "evaluations": {
                    "artificial_analysis_intelligence_index": 78.4,
                    "artificial_analysis_coding_index": 81,
                    "artificial_analysis_agentic_index": null,
                    "artificial_analysis_legal_index": 66
                },
                "pricing": { "price_1m_input_tokens": 2.5, "price_1m_output_tokens": 10, "price_1m_cache_hit": 0.25 },
                "performance_v3": { "mean_output_tokens_per_second": 91.3 }
            }]
        });
        let s = parse_aa(&body, "2026-12-18");
        let get = |b: &str| s.iter().find(|x| x.benchmark == b).map(|x| x.value);
        assert_eq!(get("Intelligence"), Some(78.4));
        assert_eq!(get("Coding"), Some(81.0));
        assert_eq!(get("Agentic"), None, "nulls are skipped");
        assert_eq!(get("Legal"), Some(66.0));
        assert_eq!(get("$ per 1M input"), Some(2.5));
        assert_eq!(get("$ per 1M output"), Some(10.0));
        assert_eq!(get("Tokens/s"), Some(91.3));
        assert_eq!(s.iter().filter(|x| x.benchmark.contains("$")).count(), 2, "cache prices are left out");
        assert!(s.iter().all(|x| x.source == SRC_AA && !x.self_reported && x.url.ends_with("gpt-6-3-astra")));
    }

    #[test]
    fn reads_vals_pages() {
        // Shapes copied from vals.ai's benchmark pages (Dec 2026).
        let table = r#"<h1 class="t">Terminal-Bench 4.1</h1><table><tr><th>#</th></tr>
            <tr> <td>7</td> <th scope="row"> <a href="/models/anthropic_claude-sonnet-5-5">Claude Sonnet 5.5</a> </th>  <td>Mini-SWE-agent</td> <td>63.64%</td> <td>$10.75</td> </tr><tr> <td>8</td> <th scope="row"> <a href="/models/anthropic_claude-opus-5-5">Claude Opus 5.5</a> </th>  <td>Mini-SWE-agent</td> <td>62.12%</td> <td>$13.48</td> </tr></table>"#;
        let (title, rows) = parse_vals(table);
        assert_eq!(title.as_deref(), Some("Terminal-Bench 4.1"));
        assert_eq!(rows, vec![("Claude Sonnet 5.5".into(), 63.64), ("Claude Opus 5.5".into(), 62.12)]);

        let chart = r#"<h1 data-x>Vals Index</h1><a href="/models/openai_gpt-6.3-astra" aria-label="GPT-6.3 Astra — 71.74% accuracy" class="bar"></a>
            <a href="/models/google_gemini-4-neon" aria-label="Gemini 4 Neon — 69.76% accuracy"></a><a aria-label="GPT-6.3 Astra — 71.74% accuracy"></a>"#;
        let (title, rows) = parse_vals(chart);
        assert_eq!(title.as_deref(), Some("Vals Index"));
        assert_eq!(rows, vec![("GPT-6.3 Astra".into(), 71.74), ("Gemini 4 Neon".into(), 69.76)]);

        let index = r#"<a href="/benchmarks/vals_index">x</a><a href="/benchmarks/terminal-bench-science">x</a>
            <a href="/benchmarks/terminal-bench-4-1">x</a><a href="/benchmarks/swebench-multimodal">x</a><a href="/benchmarks/gpqa">x</a>
            <a href="/benchmarks/vibe-code-v1-1-1">x</a><a href="/benchmarks#vals-index">x</a>"#;
        let pages = vals_pages(index);
        assert_eq!(pages, vec!["vals_index", "terminal-bench-4-1", "swebench-multimodal", "vibe-code-v1-1-1", "gpqa"]);
    }

    #[test]
    fn vendor_numbers_are_self_reported() {
        assert!(is_vendor_source("Gemini 4 Neon", "https://deepmind.google/models/gemini/"));
        assert!(is_vendor_source("Claude Haiku 5.5", "https://www.anthropic.com/news/haiku-5-5"));
        assert!(is_vendor_source("GPT-6.3 Astra", "https://openai.com/index/astra"));
        assert!(!is_vendor_source("GPT-6.3 Astra", "https://artificialanalysis.ai/models/gpt-6-3-astra"));
        assert!(!is_vendor_source("Claude Opus 5.5", "https://openai.com/x"));
    }

    #[tokio::test]
    async fn leads_add_checked_scores_for_usable_models_only() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        hub.store().set_setting("model_catalog", &serde_json::to_string(&cat())?)?;
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        let out = hub.add_checked_score(
            "Lead",
            &serde_json::json!({ "model": "gemini-4-neon", "benchmark": "CyberGym", "score": "61.2%", "source_url": "https://deepmind.google/models/gemini-4-neon" }),
        )?;
        assert!(out.contains("self-reported"));
        let note = std::fs::read_to_string(Vault::for_project(&p).root().join(NOTE))?;
        assert!(note.contains("**Gemini 4 Neon**, CyberGym: 61.2% · self-reported"), "{note}");
        let err = hub
            .add_checked_score("Lead", &serde_json::json!({ "model": "Gemini 4 Titanium", "benchmark": "CyberGym", "score": 70, "source_url": "https://deepmind.google/x" }))
            .unwrap_err();
        assert!(err.to_string().contains("can't use"));
        assert!(hub.add_checked_score("Lead", &serde_json::json!({ "model": "Gemini 4 Neon", "benchmark": "X", "score": 1, "source_url": "a screenshot" })).is_err());
        // Same model, benchmark and source replaces the old number.
        hub.add_checked_score("Lead", &serde_json::json!({ "model": "Gemini 4 Neon", "benchmark": "cybergym", "score": 62, "source_url": "https://deepmind.google/y" }))?;
        assert_eq!(hub.checked_scores().len(), 1);
        let st = hub.scores_status();
        assert_eq!((st.usable_models, st.scored_models, st.has_aa_key), (6, 1, false));
        Ok(())
    }
}
