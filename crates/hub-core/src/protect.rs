//! Protected folders: places no agent may change. Reading and running stay
//! allowed. Enforced by the hub itself, not by asking the agent nicely:
//! - every permission request that would write to, move or delete under a
//!   protected path is denied before it reaches you;
//! - the hub's own file-write handler refuses protected paths;
//! - Claude Code sessions also get deny rules for its file tools, which it
//!   enforces internally even for edits it would otherwise do on its own;
//! - agents won't start in a project whose folder is itself protected.
//!
//! "No access" folders go further: agents may not read or list them either.
//! Claude Code gets Read deny rules (which also cover its search tools) and
//! the hub denies any permission request naming them. Agents that read
//! without asking (Codex, Antigravity shell reads) can't be stopped by the
//! hub; when one does, the hub logs it as "not stopped" so you can see it.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// A fresh install protects nothing; each user adds their own folders.
pub fn defaults() -> Vec<String> {
    vec![]
}

/// Normalize: absolute, no trailing slash, symlinks resolved where possible.
pub fn normalize(p: &str) -> PathBuf {
    let p = p.trim().trim_end_matches('/');
    let path = Path::new(p);
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether `path` is a protected folder or inside one.
pub fn is_protected(protected: &[String], path: &str) -> Option<String> {
    if path.trim().is_empty() {
        return None;
    }
    let target = Path::new(path);
    let resolved = std::fs::canonicalize(target)
        .or_else(|_| target.parent().map(std::fs::canonicalize).unwrap_or(Ok(target.to_path_buf())).map(|p| p.join(target.file_name().unwrap_or_default())))
        .unwrap_or_else(|_| target.to_path_buf());
    protected
        .iter()
        .find(|p| {
            let root = normalize(p);
            resolved.starts_with(&root) || target.starts_with(Path::new(p.trim_end_matches('/')))
        })
        .cloned()
}

/// Every string anywhere in a JSON value, names of fields included (some
/// agents list changes as { "/the/path": … }).
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.push(k.clone());
            strings(x, out)
        }),
        _ => {}
    }
}

/// Whether a text names `folder` or something in it. "/Code/AppTwo" and
/// "/Code/App.bak" aren't in "/Code/App". Upper and lower case are the same
/// to a Mac's disk.
fn names(text: &str, folder: &str) -> bool {
    let text = text.replace("\\ ", " ").to_lowercase();
    let folder = folder.trim_end_matches('/').to_lowercase();
    !folder.is_empty()
        && text.match_indices(&folder).any(|(at, _)| {
            let mut after = text[at + folder.len()..].chars();
            match after.next() {
                Some('.') => !after.next().is_some_and(char::is_alphanumeric),
                Some(c) => !(c.is_alphanumeric() || c == '-' || c == '_'),
                None => true,
            }
        })
}

/// The texts of a tool call that say what it touches. A command can name a
/// path anywhere; for the other kinds only paths count, so a note that
/// mentions a protected folder can still be written.
fn touched(tool_call: &Value) -> Vec<String> {
    let mut texts = vec![];
    if let Some(r) = tool_call.get("rawInput") {
        strings(r, &mut texts);
    }
    if matches!(tool_call.get("kind").and_then(Value::as_str), Some("edit" | "delete" | "move" | "read")) {
        // Paths, commands, and the lines of a patch that name its files.
        let command = tool_call.pointer("/rawInput/command").map(|c| {
            let mut t = vec![];
            strings(c, &mut t);
            t
        });
        let patched: Vec<String> =
            texts.iter().flat_map(|t| t.lines()).filter(|l| ["*** ", "+++ ", "--- "].iter().any(|m| l.starts_with(m))).map(str::to_owned).collect();
        texts.retain(|t| ["/", "~", "file://"].iter().any(|s| t.starts_with(s)) && !t.contains('\n'));
        texts.extend(patched);
        texts.extend(command.into_iter().flatten());
    }
    if let Some(l) = tool_call.get("locations") {
        strings(l, &mut texts);
    }
    if let Some(t) = tool_call.get("title").and_then(Value::as_str) {
        texts.push(t.to_owned());
    }
    texts
}

/// Shell words that change files. A command naming a protected path with
/// none of these (ls, cat, open, running the app) is allowed.
const WRITE_WORDS: &[&str] = &[
    "rm ", "rmdir", "mv ", "cp ", "rsync", "ln ", "touch", "mkdir", "chmod", "chown", "sed -i", "perl -i", "tee ", ">", "truncate",
    "dd ", "unzip", "tar x", "tar -x", "git ", "cargo ", "npm ", "make", "install", "xattr", "codesign", "ditto", "patch", "trash",
    "osascript", "defaults write", "echo ", "printf ", "python", "node ", "ruby ", "swift",
];

/// A project's protection: folders agents may not change, and folders they
/// may not touch at all.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    pub no_change: Vec<String>,
    pub no_access: Vec<String>,
}

impl Guard {
    pub fn is_empty(&self) -> bool {
        self.no_change.is_empty() && self.no_access.is_empty()
    }
    pub fn all(&self) -> Vec<String> {
        self.no_change.iter().chain(&self.no_access).cloned().collect()
    }
    /// The path and what was stopped ("read" or "change"), if this tool call
    /// may not run.
    pub fn blocks(&self, tool_call: &Value) -> Option<(String, &'static str)> {
        if let Some(p) = mentions(&self.no_access, tool_call) {
            return Some((p, "read"));
        }
        blocked_write(&self.all(), tool_call).map(|p| (p, "change"))
    }
}

/// The first of `paths` that a tool call names anywhere (title, input, locations).
pub fn mentions(paths: &[String], tool_call: &Value) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let texts = touched(tool_call);
    paths.iter().find(|p| texts.iter().any(|t| names(t, p))).cloned()
}

/// For a permission request's tool call: the protected path it would change, if any.
pub fn blocked_write(protected: &[String], tool_call: &Value) -> Option<String> {
    if protected.is_empty() {
        return None;
    }
    let kind = tool_call.get("kind").and_then(Value::as_str).unwrap_or("other");
    let texts = touched(tool_call);
    let hit = protected.iter().find(|p| texts.iter().any(|t| names(t, p)))?;
    match kind {
        "read" | "search" | "fetch" | "think" => None,
        "execute" => {
            let cmd = texts.join(" ").to_lowercase();
            WRITE_WORDS.iter().any(|w| cmd.contains(w)).then(|| hit.clone())
        }
        // edit, delete, move, other: anything that isn't plainly a read.
        _ => Some(hit.clone()),
    }
}

/// Claude Code deny rules: no file edits under any protected path, and no
/// reads (Read rules also cover Grep and Glob) under "no access" ones.
pub fn claude_guard_rules(g: &Guard) -> Vec<String> {
    let mut out = claude_deny_rules(&g.all());
    for p in &g.no_access {
        let p = p.trim_end_matches('/');
        out.push(format!("Read(/{p}/**)"));
        out.push(format!("Read(/{p})"));
        // Read-only shell commands (ls, cat) run without asking, so they
        // need their own rule: any command naming the folder.
        out.push(format!("Bash(*{p}*)"));
        if let Ok(home) = std::env::var("HOME") {
            if let Some(rest) = p.strip_prefix(&home) {
                out.push(format!("Bash(*~{rest}*)"));
            }
        }
    }
    out
}

/// Claude Code deny rules for its file tools under each protected path.
pub fn claude_deny_rules(protected: &[String]) -> Vec<String> {
    let mut out = vec![];
    for p in protected {
        let p = p.trim_end_matches('/');
        // "//" marks an absolute path in Claude Code permission rules.
        let abs = format!("/{p}/**");
        for tool in ["Edit", "Write", "MultiEdit", "NotebookEdit"] {
            out.push(format!("{tool}({abs})"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_under_protected_paths_are_blocked_reads_are_not() {
        let p = vec!["/Users/someone/Code/MyApp".to_owned()];
        let edit = json!({ "kind": "edit", "locations": [{ "path": "/Users/someone/Code/MyApp/src/main.rs" }] });
        assert!(blocked_write(&p, &edit).is_some());
        let read = json!({ "kind": "read", "locations": [{ "path": "/Users/someone/Code/MyApp/x" }] });
        assert!(blocked_write(&p, &read).is_none());
        let rm = json!({ "kind": "execute", "rawInput": { "command": "rm -rf \"/Users/someone/Code/MyApp/target\"" } });
        assert!(blocked_write(&p, &rm).is_some());
        let ls = json!({ "kind": "execute", "rawInput": { "command": "ls \"/Users/someone/Code/MyApp\"" } });
        assert!(blocked_write(&p, &ls).is_none());
        let elsewhere = json!({ "kind": "edit", "locations": [{ "path": "/tmp/notes.md" }] });
        assert!(blocked_write(&p, &elsewhere).is_none());
        // A folder next to it, and a note that only mentions it.
        let sibling = json!({ "kind": "edit", "locations": [{ "path": "/Users/someone/Code/MyAppTwo/x" }] });
        assert!(blocked_write(&p, &sibling).is_none());
        let note = json!({ "kind": "edit", "title": "Write notes.md", "rawInput": { "path": "/tmp/notes.md", "content": "See /Users/someone/Code/MyApp.\nNice." } });
        assert!(blocked_write(&p, &note).is_none());
        let patch = json!({ "kind": "edit", "rawInput": { "changes": { "/Users/someone/Code/MyApp/a.rs": { "type": "add" } } } });
        assert!(blocked_write(&p, &patch).is_some());
        for raw in [
            json!({ "patch": "*** Begin Patch\n*** Update File: /Users/someone/Code/MyApp/a.rs\n+x" }),
            json!({ "uri": "file:///Users/someone/Code/MyApp/a.rs" }),
            json!({ "command": "rm /Users/someone/Code/MyApp/a" }),
        ] {
            assert!(blocked_write(&p, &json!({ "kind": "delete", "rawInput": raw })).is_some(), "{raw}");
        }
        let case = json!({ "kind": "execute", "rawInput": { "command": "rm -rf /users/someone/code/myapp" } });
        assert!(blocked_write(&p, &case).is_some());
        assert!(is_protected(&p, "/Users/someone/Code/MyApp/a/b").is_some());
        assert!(is_protected(&p, "/Users/someone/Code/MyAppOther").is_none());
        assert_eq!(claude_deny_rules(&p)[0], "Edit(//Users/someone/Code/MyApp/**)");
    }
}
