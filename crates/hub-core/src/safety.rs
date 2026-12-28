//! Which permission requests are plainly safe, so they run without a card.
//! Protected folders are checked before this; anything not listed here
//! (writes, deletes, pushes, network, installs) still asks you.

use serde_json::Value;

use crate::model::{Action, ProjectSettings};

/// Commands that only look at things (some only with the right options, see
/// `reads_only`).
const READ_COMMANDS: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "grep", "rg", "find", "pwd", "echo", "file", "stat", "du", "tree", "which", "type",
    "less", "sort", "uniq", "cut", "diff", "basename", "dirname", "realpath", "date", "whoami", "uname", "printf", "true",
    "jq", "sw_vers", "afinfo", "mdls", "shasum", "md5", "column", "nl", "od", "xxd", "hexdump", "sed", "awk", "cd",
];
/// Where the system keeps those commands. `./ls` is somebody's script.
const SYSTEM_BINS: &[&str] = &["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];
/// Git subcommands that don't change anything.
const GIT_READS: &[&str] = &["status", "log", "diff", "show", "rev-parse", "ls-files", "blame"];

/// A shell line, taken apart the way the shell would.
#[derive(Default)]
struct Shell {
    /// Each command's words, quotes and escapes removed. Commands inside
    /// `$(…)` and backticks are in here too.
    commands: Vec<Vec<String>>,
    /// It writes to a file (not /dev/null).
    redirects: bool,
    /// It runs a command inside another one: `$(…)`, backticks, `<(…)`.
    nested: bool,
    /// What it touches depends on a variable or a `{a,b}` list.
    expands: bool,
    /// A quote or bracket never closes.
    broken: bool,
}

fn parse(cmd: &str) -> Shell {
    let mut out = Shell::default();
    parse_into(&cmd.chars().collect::<Vec<_>>(), &mut out, 0);
    out
}

/// The end of a `$(…)` that starts just before `i`, quotes minded.
fn closing(c: &[char], mut i: usize) -> Option<usize> {
    let (mut depth, mut quote) = (1, None);
    while i < c.len() {
        match (quote, c[i]) {
            (q, '\\') if q != Some('\'') => i += 1,
            (Some(q), x) if x == q => quote = None,
            (Some(_), _) => {}
            (None, x @ ('\'' | '"')) => quote = Some(x),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_into(c: &[char], out: &mut Shell, depth: usize) {
    if depth > 8 {
        out.broken = true;
        return;
    }
    let mut words: Vec<String> = vec![];
    // `None` between words, so that '' still counts as one.
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    // The next word is where output goes, not an argument.
    let mut target = false;
    let mut i = 0;
    macro_rules! end_word {
        () => {
            if let Some(w) = word.take() {
                if std::mem::take(&mut target) {
                    out.redirects |= w != "/dev/null";
                } else {
                    words.push(w);
                }
            }
        };
    }
    macro_rules! end_command {
        () => {
            end_word!();
            // `echo x >` with nothing after it.
            out.broken |= std::mem::take(&mut target);
            if !words.is_empty() {
                out.commands.push(std::mem::take(&mut words));
            }
        };
    }
    while i < c.len() {
        let (x, next) = (c[i], c.get(i + 1).copied());
        // Quotes and escapes.
        if quote == Some('\'') {
            if x == '\'' {
                quote = None;
            } else {
                word.get_or_insert_default().push(x);
            }
            i += 1;
            continue;
        }
        if x == '\\' {
            match next {
                Some('\n') => {}
                Some(n) => {
                    let w = word.get_or_insert_default();
                    if quote.is_some() && !matches!(n, '"' | '\\' | '$' | '`') {
                        w.push('\\');
                    }
                    w.push(n);
                }
                None => out.broken = true,
            }
            i += 2;
            continue;
        }
        // $'…': its own quoting, where \' doesn't end it.
        if x == '$' && next == Some('\'') && quote.is_none() {
            out.expands = true;
            i += 2;
            let w = word.get_or_insert_default();
            while i < c.len() && c[i] != '\'' {
                if c[i] != '\\' {
                    w.push(c[i]);
                    i += 1;
                    continue;
                }
                // A character by its number (\x72, \162), or an escaped one.
                i += 1;
                let hex = c.get(i) == Some(&'x');
                let (from, radix, most) = if hex { (i + 1, 16, 2) } else { (i, 8, 3) };
                let digits: String = c[from.min(c.len())..].iter().take(most).take_while(|d| d.is_digit(radix)).collect();
                match u32::from_str_radix(&digits, radix).ok().and_then(char::from_u32) {
                    Some(ch) => {
                        w.push(ch);
                        i = from + digits.len();
                    }
                    None => {
                        w.extend(c.get(i));
                        i += 1;
                    }
                }
            }
            out.broken |= i >= c.len();
            i += 1;
            continue;
        }
        // Commands inside commands, also within double quotes.
        let inner = match (x, next) {
            ('$', Some('(')) => Some((i + 2, closing(c, i + 2))),
            ('<' | '>', Some('(')) if quote.is_none() => Some((i + 2, closing(c, i + 2))),
            ('`', _) => Some((i + 1, c[i + 1..].iter().position(|x| *x == '`').map(|n| i + 1 + n))),
            _ => None,
        };
        if let Some((from, to)) = inner {
            out.nested = true;
            out.broken |= to.is_none();
            let to = to.unwrap_or(c.len());
            let mut code: Vec<char> = c[from..to].to_vec();
            if x == '`' {
                // Inside backticks a backslash is written twice.
                code = code.into_iter().collect::<String>().replace("\\\\", "\\").chars().collect();
            }
            parse_into(&code, out, depth + 1);
            word.get_or_insert_default().push('$');
            i = to + 1;
            continue;
        }
        if x == '$' && next.is_some_and(|n| n.is_alphanumeric() || matches!(n, '_' | '{' | '@' | '*' | '\'' | '"')) {
            out.expands = true;
        }
        if quote.is_some() {
            if x == '"' {
                quote = None;
            } else {
                word.get_or_insert_default().push(x);
            }
            i += 1;
            continue;
        }
        match x {
            '\'' | '"' => {
                quote = Some(x);
                word.get_or_insert_default();
            }
            '>' => {
                // `2>file`: the 2 isn't an argument.
                if word.as_ref().is_some_and(|w| w.chars().all(|c| c.is_ascii_digit())) {
                    word = None;
                }
                end_word!();
                if next == Some('>') || next == Some('|') {
                    i += 1;
                }
                if c.get(i + 1) == Some(&'&') {
                    // `2>&1` goes to a stream; `>&file` to a file.
                    i += 1;
                    if c.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == '-') {
                        i += 1;
                    } else {
                        target = true;
                    }
                } else {
                    target = true;
                }
            }
            '<' => end_word!(),
            '&' if next == Some('>') => end_word!(),
            ';' | '&' | '|' | '\n' | '(' | ')' => {
                end_command!();
            }
            '#' if word.is_none() => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            // Only these split words in a shell; a no-break space or \r is part of one.
            ' ' | '\t' => end_word!(),
            x => {
                out.expands |= x == '{';
                word.get_or_insert_default().push(x);
            }
        }
        i += 1;
    }
    out.broken |= quote.is_some();
    end_command!();
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

fn base(w: &str) -> &str {
    w.rsplit('/').next().unwrap_or(w)
}

/// A sed script that only prints, drops or replaces text: `w` and `e`
/// (also as flags of `s`) write files and run commands.
fn sed_script_reads(script: &str) -> bool {
    script.split([';', '\n']).map(str::trim).filter(|p| !p.is_empty()).all(|p| {
        let p = p.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ',' | '$' | '!' | ' ' | '~' | '+'));
        if matches!(p, "p" | "d" | "q" | "=" | "n" | "N" | "P" | "D" | "G" | "H" | "h" | "g" | "x") {
            return true;
        }
        let mut c = p.chars();
        if c.next() != Some('s') {
            return false;
        }
        let Some(sep) = c.next().filter(|s| !s.is_alphanumeric() && *s != '\\') else { return false };
        let parts: Vec<&str> = p[1 + sep.len_utf8()..].split(sep).collect();
        parts.len() == 3 && parts[2].chars().all(|c| matches!(c, 'g' | 'p' | 'i' | 'I') || c.is_ascii_digit())
    })
}

/// A command that only looks at things, with options that keep it that way.
fn reads_only(words: &[String]) -> bool {
    let Some((first, args)) = words.split_first() else { return true };
    if first.contains('/') && !first.rsplit_once('/').is_some_and(|(dir, _)| SYSTEM_BINS.contains(&dir)) {
        return false;
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Long options can be shortened (`--outp`), so these match beginnings.
    let any = |starts: &[&str]| args.iter().any(|a| starts.iter().any(|s| a.starts_with(s)));
    // A one-letter option, also bundled with others: `-ro`.
    let letter = |l: char| args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(l));
    // Numbers count too: `uniq a 5` writes a file called 5.
    let plain = || args.iter().filter(|a| !a.starts_with('-')).count();
    let name = base(first);
    match name {
        "git" => git_reads(&args),
        "find" => !any(&["-exec", "-ok", "-delete", "-fprint", "-fls"]),
        "sort" => !letter('o') && !any(&["--o", "--co", "--fi"]),
        "uniq" => plain() <= 1,
        "xxd" => !letter('r') && plain() <= 1,
        "tree" => !letter('o') && !any(&["--o"]),
        "less" => !letter('o') && !letter('O') && !any(&["--l", "--L", "+"]),
        "rg" => !any(&["--pre", "--hostname-bin"]),
        "date" => !letter('s') && !any(&["--s"]),
        "file" => !letter('C') && !any(&["--c"]),
        "sed" => {
            let mut scripts: Vec<&str> = vec![];
            let mut words = args.iter();
            let mut files: Vec<&str> = vec![];
            while let Some(a) = words.next() {
                match *a {
                    "-n" | "-E" | "-r" | "-nE" | "-nr" | "-En" => {}
                    "-e" | "-ne" => scripts.extend(words.next()),
                    a if a.starts_with('-') => return false,
                    _ => files.push(a),
                }
            }
            if scripts.is_empty() {
                scripts.extend(files.first());
            }
            scripts.iter().all(|s| sed_script_reads(s))
        }
        "awk" => {
            !any(&["-f", "-i", "-l", "-E", "--"])
                && !args.iter().any(|a| a.contains('>') || a.contains('|') || a.contains("system") || a.contains("getline") || a.contains('@'))
        }
        _ => READ_COMMANDS.contains(&name),
    }
}

/// The words of a git command from its subcommand on (`-C dir` and the like
/// come before it).
fn git_subcommand<'a>(args: &'a [&'a str]) -> &'a [&'a str] {
    let mut i = 0;
    while let Some(a) = args.get(i).filter(|a| a.starts_with('-')) {
        i += if matches!(*a, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path" | "--config-env") { 2 } else { 1 };
    }
    args.get(i..).unwrap_or_default()
}

fn git_reads(args: &[&str]) -> bool {
    let rest = git_subcommand(args);
    let globals = &args[..args.len() - rest.len()];
    // `-c` can set a command to run.
    if globals.iter().any(|a| a.starts_with('-') && !matches!(*a, "-C" | "--no-pager" | "-P" | "--no-optional-locks")) {
        return false;
    }
    let Some((sub, args)) = rest.split_first() else { return true };
    match *sub {
        // Without --list, a name here makes a branch.
        "branch" => {
            let list = args.contains(&"--list") || args.contains(&"-l");
            args.iter().all(|a| match a.strip_prefix('-') {
                None => list,
                Some(_) => {
                    matches!(*a, "-a" | "-r" | "-v" | "-vv" | "-av" | "-avv" | "-rv" | "-l" | "--list" | "--all" | "--remotes" | "--verbose" | "--show-current" | "--no-color")
                        || a.starts_with("--sort=")
                        || a.starts_with("--format=")
                }
            })
        }
        "remote" => matches!(args, [] | ["-v"] | ["--verbose"]) || matches!(args.first(), Some(&"show" | &"get-url")),
        sub => GIT_READS.contains(&sub) && !args.iter().any(|a| a.starts_with("--ou") || a.starts_with("--ext")),
    }
}

fn command_is_read_only(cmd: &str) -> bool {
    let sh = parse(cmd);
    // A variable or {a,b} can turn into an option that writes.
    !sh.redirects && !sh.nested && !sh.broken && !sh.expands && sh.commands.iter().all(|w| reads_only(w))
}

fn texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
        Value::Object(o) => o.values().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// The hub's own tools: they enforce their own approvals.
pub fn is_hub_tool(title: &str) -> bool {
    const HUB_TOOLS: &[&str] = &[
        "set_what", "split_work", "save_model_research", "message_agent", "list_team", "ask_owner", "finish_run", "owner_ai_choices", "app_guide", "read_vault",
        "write_vault_note", "add_model_score", "listen_to_audio", "suggest_about_me", "request_connectors",
    ];
    // Each agent names them its own way: "exarca-agents: read_vault", "MCP Tool read_vault"…
    title.starts_with("exarca-agents")
        || title.starts_with("mcp__exarca-agents")
        || title.contains("(exarca-agents MCP")
        || title.split(|c: char| !(c.is_alphanumeric() || c == '_')).last().is_some_and(|w| HUB_TOOLS.contains(&w))
}

/// Things that still need you even inside the sandbox: deleting, and
/// anything that sends data off the Mac or publishes it.
const SANDBOX_ASK: &[(&[&str], Risk)] = &[
    (&["rm ", "rmdir", "unlink ", "shred", "trash ", "-delete", "git clean", "git reset --hard"], Risk::DELETE),
    (
        &[
            "git push", "git send-email", "publish", "upload", "gh pr", "gh release", "gh repo", "gh gist", "gh api", "scp ", "sftp ",
            "ssh ", "rsync ", "ftp ", "nc ", "mail ", "sendmail", "-x post", "-x put", "--method", "requests.post", "requests.put",
            "urlopen(", "git remote add",
        ],
        Risk::SEND,
    ),
    (&["osascript", "gh repo delete"], Risk::ALWAYS),
];

/// Why a tool call needs you.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Risk {
    pub delete: bool,
    pub send: bool,
    /// Asks even with full access: it reaches past the wall (other apps, by
    /// Apple Events) or deletes a whole repository online.
    pub always: bool,
}

impl Risk {
    const NONE: Risk = Risk { delete: false, send: false, always: false };
    const DELETE: Risk = Risk { delete: true, ..Risk::NONE };
    const SEND: Risk = Risk { send: true, ..Risk::NONE };
    const ALWAYS: Risk = Risk { always: true, ..Risk::NONE };

    pub fn any(self) -> bool {
        self != Risk::NONE
    }

    fn when(self, yes: bool) -> Risk {
        if yes { self } else { Risk::NONE }
    }

    /// What the owner would allow for the project to stop these questions;
    /// `None` when nothing short of an answer each time will do.
    pub fn actions(self) -> Option<Vec<Action>> {
        let mut out = vec![];
        if self.delete {
            out.push(Action::Delete);
        }
        if self.send {
            out.push(Action::SendOut);
        }
        (!self.always && !out.is_empty()).then_some(out)
    }
}

impl std::ops::BitOr for Risk {
    type Output = Risk;
    fn bitor(self, o: Risk) -> Risk {
        Risk { delete: self.delete || o.delete, send: self.send || o.send, always: self.always || o.always }
    }
}

impl std::iter::Sum for Risk {
    fn sum<I: Iterator<Item = Risk>>(all: I) -> Risk {
        all.fold(Risk::NONE, |a, b| a | b)
    }
}

/// Commands that delete, or send something off the computer, however they
/// are called (`/bin/rm`, `\rm`, inside `sh -c`).
const ASK_COMMANDS: &[(&[&str], Risk)] = &[
    (&["rm", "rmdir", "unlink", "shred", "srm", "trash"], Risk::DELETE),
    (&["scp", "sftp", "ssh", "rsync", "ftp", "nc", "ncat", "netcat", "telnet", "mail", "mailx", "sendmail"], Risk::SEND),
    (&["osascript"], Risk::ALWAYS),
];

/// Commands that run the command that comes after their own options.
const WRAPPERS: &[&str] = &["env", "sudo", "xargs", "timeout", "gtimeout", "nice", "caffeinate", "parallel", "find", "stdbuf"];

/// Whether a command, as the shell would run it, deletes or sends.
fn asks(words: &[String], depth: usize) -> Risk {
    const PREFIXES: &[&str] = &["then", "do", "else", "elif", "if", "while", "until", "!", "{", "time", "builtin", "command", "exec", "nohup"];
    let words: Vec<&str> = words.iter().map(String::as_str).skip_while(|w| is_assignment(w) || PREFIXES.contains(w)).collect();
    let Some((first, args)) = words.split_first() else { return Risk::NONE };
    let name = base(first).to_lowercase();
    if let Some((_, risk)) = ASK_COMMANDS.iter().find(|(names, _)| names.contains(&name.as_str())) {
        return *risk;
    }
    let script = |s: &str| -> Risk { if depth < 4 { parse(s).commands.iter().map(|w| asks(w, depth + 1)).sum() } else { Risk::NONE } };
    match name.as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => {
            // The script comes after -c, maybe with more options in between (-euo pipefail -c '…').
            let c = args.iter().position(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'));
            let after_c: Risk = c.map_or(&[][..], |c| &args[c + 1..]).iter().filter(|s| !s.starts_with('-')).map(|s| script(s)).sum();
            // Given as text (`bash <<< '…'`), not as a script's name.
            after_c | args.iter().filter(|s| s.contains(' ')).map(|s| script(s)).sum()
        }
        "eval" => script(&args.join(" ")),
        // These run the command that comes after their own options.
        name if WRAPPERS.contains(&name) => {
            let deletes = Risk::DELETE.when(name == "find" && args.contains(&"-delete"));
            let runs: Risk = (0..args.len()).map(|i| {
                let starts = name != "find" || i > 0 && matches!(args[i - 1], "-exec" | "-execdir" | "-ok" | "-okdir");
                let rest: Vec<String> = args[i..].iter().map(|a| a.to_string()).collect();
                // Not into another of these: this loop already tries every word
                // after it, and nesting them would take forever.
                if starts && depth < 4 && !args[i].starts_with('-') && !WRAPPERS.contains(&base(args[i])) { asks(&rest, depth + 1) } else { Risk::NONE }
            }).sum();
            deletes | runs
        }
        "curl" => Risk::SEND.when(curl_sends(args)) | Risk::ALWAYS.when(asks_delete(args)),
        "gh" => {
            // Subcommands come before or after options, so look at the words.
            let words: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with('-')).collect();
            let has = |w: &str| words.contains(&w);
            Risk::SEND.when(["pr", "release", "repo", "gist", "api"].iter().any(|w| has(w)))
                | Risk::ALWAYS.when(has("repo") && has("delete") || has("api") && asks_delete(args))
        }
        "wget" => Risk::SEND.when(args.iter().any(|a| a.starts_with("--post-") || a.starts_with("--body-") || a.starts_with("--method"))),
        "git" => {
            let rest = git_subcommand(args);
            let Some((sub, args)) = rest.split_first() else { return Risk::NONE };
            let has = |flags: &[&str]| args.iter().any(|a| flags.contains(a));
            match *sub {
                "push" | "send-email" => Risk::SEND,
                "clean" | "rm" => Risk::DELETE,
                "reset" => Risk::DELETE.when(has(&["--hard"])),
                "remote" => Risk::SEND.when(has(&["add", "set-url"])),
                "branch" => Risk::DELETE.when(has(&["-d", "-D", "--delete"])),
                "tag" => Risk::DELETE.when(has(&["-d", "--delete"])),
                "stash" => Risk::DELETE.when(has(&["drop", "clear"])),
                _ => Risk::NONE,
            }
        }
        _ => Risk::NONE,
    }
}

/// Whether a request to a web service is a DELETE (`-X DELETE`, `-XDELETE`,
/// `--method=delete`): what it removes online can't be put back from here.
fn asks_delete(args: &[&str]) -> bool {
    args.iter().any(|a| {
        let a = a.to_lowercase();
        a == "delete" || a.starts_with('-') && (a.ends_with("=delete") || !a.starts_with("--") && a.ends_with("xdelete"))
    })
}

/// Whether any command on a line deletes or sends, also one kept in a
/// variable set on the same line (`X=rm; $X file`).
fn line_asks(text: &str) -> Risk {
    let commands = parse(text).commands;
    let set: Vec<(&str, &str)> = commands.iter().flatten().filter(|w| is_assignment(w)).filter_map(|w| w.split_once('=')).collect();
    commands
        .iter()
        .map(|w| {
            let line = w.join(" ");
            let filled = |(k, v): &(&str, &str)| -> Risk {
                let filled = line.replace(&format!("${{{k}}}"), v).replace(&format!("${k}"), v);
                if filled == line { Risk::NONE } else { parse(&filled).commands.iter().map(|w| asks(w, 1)).sum() }
            };
            asks(w, 0) | set.iter().map(filled).sum()
        })
        .sum()
}

/// The same question without understanding the line: any spot that looks
/// like one of these commands counts. For what the parser can't see into: a
/// quote in file text, a script handed to python, a wrapper it doesn't know.
fn looks_like_asking(text: &str) -> Risk {
    text.split([';', '&', '|', '\n', '(', ')', '`']).map(|part| -> Risk {
        let words: Vec<String> = part.split([' ', '\t', '"', '\'', ',', '[', ']']).filter(|w| !w.is_empty()).map(str::to_owned).collect();
        (0..words.len()).map(|i| {
            let system = words[i].rsplit_once('/').is_some_and(|(dir, _)| SYSTEM_BINS.contains(&dir));
            if system || matches!(base(&words[i]), "curl" | "wget" | "git" | "gh") { asks(&words[i..], 4) } else { Risk::NONE }
        }).sum()
    }).sum()
}

/// Whether a curl command sends more than a plain request for a page.
fn curl_sends(args: &[&str]) -> bool {
    let reads = |method: Option<&str>| method.is_some_and(|m| matches!(m.to_uppercase().as_str(), "GET" | "HEAD"));
    let mut words = args.iter();
    while let Some(a) = words.next() {
        if let Some(long) = a.strip_prefix("--") {
            let (flag, value) = long.split_once('=').map_or((long, None), |(f, v)| (f, Some(v)));
            match flag {
                "request" if !reads(value.or_else(|| words.next().copied())) => return true,
                "json" | "config" | "upload-file" | "mail-rcpt" => return true,
                f if f.starts_with("data") || f.starts_with("form") => return true,
                _ => {}
            }
        } else if let Some(short) = a.strip_prefix('-') {
            // Bundled letters, until one that takes the rest as its value.
            for (i, l) in short.char_indices() {
                let rest = Some(&short[i + l.len_utf8()..]).filter(|r| !r.is_empty());
                match l {
                    'd' | 'F' | 'T' | 'K' => return true,
                    'X' if !reads(rest.or_else(|| words.next().copied())) => return true,
                    'X' => break,
                    'A' | 'b' | 'c' | 'C' | 'D' | 'e' | 'E' | 'h' | 'H' | 'm' | 'o' | 'P' | 'Q' | 'r' | 't' | 'u' | 'U' | 'w' | 'x' | 'y' | 'Y' | 'z' => {
                        if rest.is_none() {
                            words.next();
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    false
}

/// A command with its `\\` line breaks taken out, as the shell does first.
fn joined_lines(cmd: &str) -> String {
    cmd.replace("\\\n", "")
}

/// The shell command a tool call runs, if it says.
fn command_of(tool_call: &Value) -> Option<String> {
    let cmd = match tool_call.pointer("/rawInput/command")? {
        Value::Array(a) => {
            let words: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
            match words.as_slice() {
                // ["bash", "-lc", "the command"]
                [sh, flag, script] if matches!(base(sh), "sh" | "bash" | "zsh") && flag.starts_with('-') && flag.ends_with('c') => script.to_string(),
                w => w.join(" "),
            }
        }
        c => c.as_str()?.to_owned(),
    };
    (!cmd.trim().is_empty()).then_some(cmd)
}

/// Inside the sandbox the Mac itself limits what an agent can read and
/// change, so commands, scripts, installs into the project and builds run
/// without asking. Only deleting and sending things out still ask.
pub fn sandboxed_needs_you(tool_call: &Value) -> bool {
    sandboxed_risk(tool_call).any()
}

/// As [`sandboxed_needs_you`], saying why.
fn sandboxed_risk(tool_call: &Value) -> Risk {
    let kind = tool_call.get("kind").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "delete" => return Risk::DELETE | command_risk(tool_call),
        // Writing or reading a file inside the wall: its text is content,
        // not a command ("published" in a review isn't a publish).
        // Fetching a web page (benchmark research) is a read too.
        "edit" | "read" | "search" | "think" | "fetch" => return Risk::NONE,
        _ => {}
    }
    let mut all = vec![];
    if let Some(r) = tool_call.get("rawInput") {
        texts(r, &mut all);
    }
    // Text written to a file through a quoted heredoc is content too.
    let mut all: Vec<String> = all.iter().map(|t| without_file_text(&joined_lines(t))).collect();
    if let Some(t) = tool_call.get("title").and_then(Value::as_str) {
        all.push(without_file_text(&joined_lines(t)));
    }
    let parsed: Risk = all.iter().map(|t| line_asks(t) | looks_like_asking(t)).sum();
    let text = format!(" {} ", all.join(" ").to_lowercase());
    // A command a script runs: system("rm …").
    let text = text.replace("system(\"", " ").replace("system('", " ");
    let text = text.replace(['\n', '\t', ';', '&', '|', '(', '`'], " ");
    let found = |w: &&str| text.contains(&format!(" {w}")) || (w.starts_with('-') || w.ends_with('(')) && text.contains(*w);
    parsed | SANDBOX_ASK.iter().map(|(words, risk)| risk.when(words.iter().any(found))).sum()
}

/// A folder inside each project, made by the hub, where agents may delete
/// freely: builds, virtualenvs, test copies and other throwaway files.
/// It is emptied when a run ends.
pub const SCRATCH_DIR: &str = ".exarca-agents/scratch";

/// `rm`/`rmdir` of plain paths that are all inside the scratch folder: no
/// globs, variables, quotes, `..` or other tricks that could reach further.
fn is_scratch_delete(segment: &str, project: &str) -> bool {
    if segment.chars().any(|c| "'\"$`*?[]{}~<>()\\".contains(c)) {
        return false;
    }
    let mut words = segment.split_whitespace().skip_while(|w| w.contains('=') && !w.starts_with('-'));
    let Some(first) = words.next() else { return false };
    if !matches!(first.rsplit('/').next(), Some("rm" | "rmdir")) {
        return false;
    }
    let project = project.trim_end_matches('/');
    let abs_root = format!("{project}/{SCRATCH_DIR}");
    // On disk, the scratch folder must be a real folder (not a link to
    // somewhere else), and each path's parent must really be inside it.
    let root = std::path::Path::new(&abs_root);
    let Ok(real_root) = std::fs::canonicalize(root) else { return false };
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let paths: Vec<&str> = words.filter(|w| !w.starts_with('-')).collect();
    !paths.is_empty()
        && paths.iter().all(|p| {
            // A trailing slash makes rm follow a link to its target.
            if p.ends_with('/') || p.split('/').any(|part| part == "..") {
                return false;
            }
            let rel = p.strip_prefix("./").unwrap_or(p);
            let full = if rel.starts_with('/') { std::path::PathBuf::from(rel) } else { std::path::Path::new(project).join(rel) };
            if !full.starts_with(&abs_root) {
                return false;
            }
            if full == root {
                return true;
            }
            full.parent().and_then(|d| std::fs::canonicalize(d).ok()).is_some_and(|d| d.starts_with(&real_root))
        })
}

/// A command with its scratch-folder deletes taken out, or `None` when the
/// command changes folder first (then relative paths can't be trusted).
fn without_scratch_deletes(cmd: &str, project: &str) -> Option<String> {
    let cmd = without_file_text(&joined_lines(cmd));
    let parts: Vec<&str> = cmd.split(|c| matches!(c, ';' | '&' | '|' | '\n')).map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(p.split_whitespace().next(), Some("cd" | "pushd" | "popd"))) {
        return None;
    }
    Some(parts.into_iter().filter(|p| !is_scratch_delete(p, project)).collect::<Vec<_>>().join("\n"))
}

/// The risk of the command in a call that says it only deletes.
fn command_risk(tool_call: &Value) -> Risk {
    command_of(tool_call).map_or(Risk::NONE, |c| sandboxed_risk(&serde_json::json!({ "kind": "execute", "rawInput": { "command": c } })))
}

/// [`sandboxed_needs_you`], except that deleting inside the project's
/// scratch folder doesn't ask.
pub fn sandboxed_needs_you_in(tool_call: &Value, project: &str) -> bool {
    sandboxed_risk_in(tool_call, project).any()
}

/// As [`sandboxed_needs_you_in`], saying why.
pub fn sandboxed_risk_in(tool_call: &Value, project: &str) -> Risk {
    let kind = tool_call.get("kind").and_then(Value::as_str).unwrap_or_default();
    let project = project.trim_end_matches('/');
    if kind == "delete" {
        let mut paths = vec![];
        if let Some(l) = tool_call.get("locations") {
            texts(l, &mut paths);
        }
        return command_risk(tool_call) | Risk::DELETE.when(paths.is_empty() || !paths.iter().all(|p| p.starts_with('/') && is_scratch_delete(&format!("rm {p}"), project)));
    }
    let command = command_of(tool_call);
    match (kind, command.and_then(|c| without_scratch_deletes(&c, project))) {
        ("execute", Some(rest)) => {
            let mut t = tool_call.clone();
            t["rawInput"]["command"] = Value::String(rest.clone());
            t["title"] = Value::String(rest);
            sandboxed_risk(&t)
        }
        _ => sandboxed_risk(tool_call),
    }
}

/// Whether the owner already allowed this tool call, for an agent inside the
/// wall: by kind for this project, or with full access.
pub fn already_allowed(tool_call: &Value, project: &str, settings: &ProjectSettings) -> bool {
    let risk = sandboxed_risk_in(tool_call, project);
    if risk.always || !settings.sandbox {
        return false;
    }
    settings.approvals.full || risk.actions().is_some_and(|a| a.iter().all(|a| settings.allows(*a)))
}

const AUDIO_EXT: &[&str] = &["wav", "mp3", "aif", "aiff", "flac", "m4a", "aac", "ogg"];

pub fn is_audio(path: &str) -> bool {
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default();
    AUDIO_EXT.contains(&ext.to_lowercase().as_str())
}

/// More kinds of sound file, which `listen_to_audio` doesn't take.
const MORE_AUDIO: &[&str] = &["opus", "caf", "aifc", "oga", "m4b", "m4r", "wma", "weba", "amr", "wv", "ape", "alac", "au", "w64", "rf64", "ac3"];

/// Whether an agent asks to open a sound file itself, which hands the sound
/// to the company behind its model.
pub fn opens_audio(tool_call: &Value) -> bool {
    let mut paths = vec![];
    for k in ["locations", "rawInput"] {
        if let Some(v) = tool_call.get(k) {
            texts(v, &mut paths);
        }
    }
    tool_call.get("kind").and_then(Value::as_str) == Some("read") && paths.iter().any(|p| {
            let p = p.trim();
            let ext = p.rsplit('.').next().unwrap_or_default().to_lowercase();
            is_audio(p) || MORE_AUDIO.contains(&ext.as_str())
        })
}

/// The heredoc marker of a line that writes a quoted heredoc to a file
/// (`cat > f <<'EOF'`, `tee f <<"EOF"`), if it is one. A quoted heredoc
/// expands nothing, and cat/tee only copy it, so its body is file text.
/// Unquoted heredocs, pipes, and heredocs fed to a shell or interpreter
/// (`bash <<'EOF'`, `python3 <<'EOF'`) are not file text.
fn file_text_marker(line: &str) -> Option<String> {
    let at = line.find("<<")?;
    let (before, after) = (&line[..at], &line[at + 2..]);
    if before.contains('|') || after.contains('|') || before.contains("$(") || before.contains('`') {
        return None;
    }
    // Only the last command on the line takes the heredoc.
    let cmd = before.rsplit(|c| c == ';' || c == '&').next().unwrap_or(before).trim();
    let first = cmd.split_whitespace().next()?;
    let name = first.rsplit('/').next().unwrap_or(first);
    if !matches!(name, "cat" | "tee") {
        return None;
    }
    // cat must write to a file; tee always does.
    if name == "cat" && !(cmd.contains('>') || after.contains('>')) {
        return None;
    }
    let after = after.strip_prefix('-').unwrap_or(after).trim_start();
    let q = after.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let rest = &after[1..];
    let end = rest.find(q)?;
    let marker = &rest[..end];
    (!marker.is_empty() && marker.chars().all(|c| c.is_alphanumeric() || c == '_')).then(|| marker.to_owned())
}

/// A command with the bodies of quoted cat/tee heredocs taken out, so words
/// in the text being written ("upload", "git push") don't count as commands.
pub(crate) fn without_file_text(cmd: &str) -> String {
    let mut out = vec![];
    let mut skipping: Option<String> = None;
    for line in cmd.lines() {
        if let Some(m) = &skipping {
            if line.trim() == m {
                skipping = None;
                out.push(line);
            }
            continue;
        }
        skipping = file_text_marker(line);
        out.push(line);
    }
    out.join("\n")
}

/// Safe to allow without asking: hub tools, reads and searches, and shell
/// commands that only read. Paths outside the project only count as safe
/// when the sandbox is on (it stops them at the system level).
pub fn is_safe(tool_call: &Value, project: &str, readable: &[String], sandboxed: bool) -> bool {
    let title = tool_call.get("title").and_then(Value::as_str).unwrap_or_default();
    // A shell command's title is the command itself, so `rm -rf x/read_vault`
    // ends in a hub tool's name: only calls that aren't commands count.
    if is_hub_tool(title) && tool_call.pointer("/rawInput/command").is_none() {
        return true;
    }
    let kind = tool_call.get("kind").and_then(Value::as_str).unwrap_or_default();
    let cmd = (kind == "execute").then(|| command_of(tool_call).unwrap_or_else(|| title.trim_matches('`').to_owned()));
    if !sandboxed && !stays_inside(tool_call, cmd.as_deref(), project, readable) {
        return false;
    }
    match (kind, cmd) {
        ("read" | "search" | "think" | "fetch", _) => true,
        ("execute", Some(cmd)) => command_is_read_only(&cmd),
        _ => false,
    }
}

/// Without the wall: whether a tool call only edits files that `inside` (it
/// gives the real path of one in the project) knows. Files in dot folders,
/// such as `.claude` and `.git`, can change what runs later, so those ask.
pub fn edits_only(tool_call: &Value, inside: impl Fn(&str) -> Option<std::path::PathBuf>) -> bool {
    if tool_call.get("kind").and_then(Value::as_str) != Some("edit") {
        return false;
    }
    let mut paths = vec![];
    for l in tool_call.get("locations").and_then(Value::as_array).into_iter().flatten() {
        match l.get("path").and_then(Value::as_str) {
            Some(p) => paths.push(p),
            None => return false,
        }
    }
    let named = ["file_path", "filePath", "path", "notebook_path"].iter().filter_map(|k| tool_call.get("rawInput")?.get(k)?.as_str());
    paths.extend(named);
    !paths.is_empty() && paths.iter().all(|p| inside(p).is_some_and(|real| !in_dot_folder(&real)))
}

/// Whether a real path is a hidden file or sits in a hidden folder.
pub fn in_dot_folder(real: &std::path::Path) -> bool {
    real.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// Without the wall: whether every path a tool call names is in the project
/// or a folder it may read. What can't be told from the text (variables,
/// `..`, `~`) counts as outside.
fn stays_inside(tool_call: &Value, cmd: Option<&str>, project: &str, readable: &[String]) -> bool {
    let inside = |p: &str| {
        let path = std::path::Path::new(p);
        if p.starts_with('~') || path.components().any(|c| c == std::path::Component::ParentDir) {
            return false;
        }
        !p.starts_with('/')
            || p == "/dev/null"
            || std::iter::once(project).chain(readable.iter().map(String::as_str)).any(|root| !root.trim_end_matches('/').is_empty() && path.starts_with(root))
    };
    let mut paths = vec![];
    if let Some(l) = tool_call.get("locations") {
        texts(l, &mut paths);
    }
    if let Some(cmd) = cmd {
        let sh = parse(cmd);
        // A bare `cd` goes home, and what follows is read from there.
        let leaves = |w: &Vec<String>| w[0] == "cd" && w.get(1).is_none_or(|d| d.starts_with('-'));
        if sh.expands || sh.nested || sh.broken || sh.commands.iter().any(leaves) {
            return false;
        }
        for w in sh.commands.into_iter().flat_map(|w| w.into_iter().skip(1)) {
            // `--file=/x` and `-f/x` name a path too.
            if w.starts_with('-') {
                if let Some(at) = w.find('=').map(|i| i + 1).or_else(|| w.find(['/', '~']).filter(|_| !w.starts_with("--"))) {
                    paths.push(w[at..].to_owned());
                }
            } else {
                paths.push(w);
            }
        }
        // The rest of the input counts too: the folder it runs in, say.
        let mut rest = vec![];
        for (_, v) in tool_call.get("rawInput").and_then(Value::as_object).into_iter().flatten().filter(|(k, _)| *k != "command") {
            texts(v, &mut rest);
        }
        paths.extend(rest.iter().flat_map(|t| t.split_whitespace()).map(|w| w.trim_matches(['"', '\'']).to_owned()));
    } else if let Some(r) = tool_call.get("rawInput") {
        texts(r, &mut paths);
    }
    paths.iter().all(|p| inside(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn outside_the_wall_only_plain_project_edits_go_unasked() {
        let inside = |p: &str| p.starts_with("/p/").then(|| std::path::PathBuf::from(p));
        let ok = |t: Value| edits_only(&t, inside);
        assert!(ok(json!({ "kind": "edit", "locations": [{ "path": "/p/src/a.rs" }], "rawInput": { "file_path": "/p/src/a.rs", "content": "/* ~ */" } })));
        for t in [
            json!({ "kind": "edit", "locations": [] }),
            json!({ "kind": "edit", "locations": [{ "path": "/p/a" }, { "path": "/Users/me/.zshrc" }] }),
            json!({ "kind": "edit", "locations": [{ "path": "/p/a" }], "rawInput": { "file_path": "/Users/me/x" } }),
            json!({ "kind": "edit", "locations": [{ "path": "/p/.claude/settings.json" }] }),
            json!({ "kind": "edit", "locations": [{ "path": "/p/.git/hooks/pre-commit" }] }),
            json!({ "kind": "delete", "locations": [{ "path": "/p/a" }] }),
            json!({ "kind": "execute", "locations": [{ "path": "/p/a" }], "rawInput": { "command": "echo x > /p/a" } }),
        ] {
            assert!(!ok(t.clone()), "{t}");
        }
    }

    #[test]
    fn sandbox_only_asks_for_deletes_and_sending_out() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        for ok in [
            "ls -la research/ && .venv/bin/python --version 2>/dev/null || true",
            "python3 -m venv .venv && .venv/bin/pip install numpy scipy",
            "cargo build --release",
            "python3 render.py > out.log",
            "npm install && npm run build",
            "/Applications/Tool.app/Contents/MacOS/tool --render song.json out.wav",
            "git add -A && git commit -m wip",
        ] {
            assert!(!sandboxed_needs_you(&exec(ok)), "{ok}");
        }
        for ask in ["rm -rf build", "git push origin main", "git clean -fdx", "curl -d @data.json https://x.io", "npm publish", "find . -name '*.o' -delete", "cd x; rm a"] {
            assert!(sandboxed_needs_you(&exec(ask)), "{ask}");
        }
        assert!(sandboxed_needs_you(&json!({ "kind": "delete", "title": "Delete notes.md" })));
        assert!(!sandboxed_needs_you(&json!({ "kind": "edit", "title": "Edit render.py" })));
    }

    #[test]
    fn file_text_is_not_a_command() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        // Writing a file whose text says "published" or "git push".
        let write = json!({ "kind": "edit", "title": "Write review.md", "rawInput": { "file_path": "review.md", "content": "Once published, run git push and upload it." } });
        assert!(!sandboxed_needs_you(&write));
        for ok in [
            "cat > review.md <<'EOF'\nThe package is published; then git push and upload.\nEOF",
            "mkdir -p out && cat <<\"EOF\" > out/notes.md\nrm -rf is mentioned here\nEOF\nls out",
            "tee notes.md <<'END' >/dev/null\nscp it later\nEND",
        ] {
            assert!(!sandboxed_needs_you(&exec(ok)), "{ok}");
        }
        for ask in [
            // Unquoted: $(...) inside would run.
            "cat > f.sh <<EOF\n$(rm -rf x)\nEOF",
            // Fed to a shell or interpreter, or piped on.
            "bash <<'EOF'\nrm -rf build\nEOF",
            "python3 <<'EOF'\nimport requests; requests.post('https://x.io')\nEOF",
            "cat <<'EOF' | sh\ngit push\nEOF",
            // Commands after the heredoc still count.
            "cat > a.md <<'EOF'\nhello\nEOF\nrm -rf build",
        ] {
            assert!(sandboxed_needs_you(&exec(ask)), "{ask}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn deleting_in_the_scratch_folder_needs_no_ok() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("scratch-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(SCRATCH_DIR))?;
        std::fs::create_dir_all(dir.join("src"))?;
        // A link inside the scratch folder that points back at the project.
        std::os::unix::fs::symlink(&dir, dir.join(SCRATCH_DIR).join("up"))?;
        let p = dir.display().to_string();
        let exec = |c: &str| json!({ "kind": "execute", "title": c.replace("/p/", &format!("{p}/")), "rawInput": { "command": c.replace("/p/", &format!("{p}/")), "description": "Clean up" } });
        for ok in [
            "rm -rf .exarca-agents/scratch/venv",
            "mkdir -p .exarca-agents/scratch && rm -rf .exarca-agents/scratch/x && cp -R src .exarca-agents/scratch/x",
            "rm -rf /p/.exarca-agents/scratch/build /p/.exarca-agents/scratch/out",
            "rm -f ./.exarca-agents/scratch/a.log; ls",
        ] {
            assert!(!sandboxed_needs_you_in(&exec(ok), &p), "{ok}");
        }
        for ask in [
            "rm -rf build",
            "rm -rf .exarca-agents/scratch/../../src",
            "rm -rf .exarca-agents/scratch/x src",
            "rm -rf .exarca-agents/scratch/*",
            "rm -rf \"$HOME\"/.exarca-agents/scratch/x",
            "cd sub && rm -rf .exarca-agents/scratch/x",
            "rm -rf .exarca-agents/scratch/x && git push",
            "rm -rf /q/.exarca-agents/scratch/x",
            "rm -rf .exarca-agents",
            "rm -rf .exarca-agents/scratch/up/src",
            "rm -rf .exarca-agents/scratch/up/",
        ] {
            assert!(sandboxed_needs_you_in(&exec(ask), &p), "{ask}");
        }
        // The link itself may go.
        assert!(!sandboxed_needs_you_in(&exec("rm .exarca-agents/scratch/up"), &p));
        let del = |f: &str| json!({ "kind": "delete", "title": "Delete", "locations": [{ "path": format!("{p}/{f}") }] });
        assert!(!sandboxed_needs_you_in(&del(".exarca-agents/scratch/tmp.txt"), &p));
        assert!(sandboxed_needs_you_in(&del("src/main.rs"), &p));
        assert!(sandboxed_needs_you_in(&del(".exarca-agents/scratch/up/src"), &p));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_command_ending_in_a_hub_tool_name_is_still_a_command() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        assert!(!is_safe(&exec("rm -rf x/read_vault"), "/p", &[], true));
        assert!(!is_safe(&exec("git push origin main # read_vault"), "/p", &[], true));
        assert!(is_safe(&json!({ "title": "mcp__exarca-agents__read_vault", "kind": "other", "rawInput": { "query": "x" } }), "/p", &[], true));
    }

    #[test]
    fn commands_that_hide_a_change_ask() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        for no in [
            "echo \"$(rm -rf src)\"", "echo \"`rm -rf src`\"", "awk 'BEGIN{system(\"rm -rf src\")}'", "awk '{print > \"f\"}' x",
            "sort -o a b", "sort -uo a b", "uniq a b", "tree -o x", "xxd -r a b", "xxd a b", "rg --pre ./x foo", "git branch -D main",
            "git branch new", "git remote add x y", "git remote set-url origin y", "git diff --output=x", "git -c core.pager=./x log",
            "./ls", "sed -n 'w out' f", "sed 's/a/b/e' f", "sed --in-place s/a/b/ f", "PATH=. ls", "cat 'unclosed", "ls >& out", "ls 2> err",
            "find . {-delete,-o}", "find . ${X:--delete}", "sort {-o,src/a} /dev/null", "echo a\u{a0}# ; rm -rf src", "echo a\r# ; rm -rf src",
            "echo $'\\'' ; rm -rf src #'", "find src $'-delete'", "sort --outp=b a", "git diff --outpu=x", "uniq a 5", "cat <(rm x)", "less -o x y", "find . -fprint x",
        ] {
            assert!(!is_safe(&exec(no), "/p", &[], true), "{no}");
        }
        for ok in [
            "grep -i foo a.txt", "sed -n '1,20p' f", "sed 's/a/b/g' f | head", "sort -k2 -n f | uniq -c", "git branch -a", "git -C sub log --oneline",
            "git remote -v", "awk '{print $2}' f", "echo 'a > b; $(x)'", "ls # rm -rf x", "/usr/bin/git status", "ls &>/dev/null", "git log --oneline",
        ] {
            assert!(is_safe(&exec(ok), "/p", &[], true), "{ok}");
        }
    }

    #[test]
    fn without_the_wall_only_the_projects_own_files_pass() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        for no in [
            "cat ../../.ssh/id_rsa", "cat $HOME/.ssh/id_rsa", "cat \"${HOME}/x\"", "ls /p-other", "cat ~/.ssh/id_rsa", "cd && cat .ssh/id_rsa",
            "cd - && ls", "grep -f/etc/passwd x", "grep --file=/etc/passwd x", "cat {/etc/passwd,x}", "cat /p/../etc/passwd",
        ] {
            assert!(!is_safe(&exec(no), "/p", &[], false), "{no}");
        }
        for ok in ["cat a.md", "ls /p/src", "grep -n 'foo$' src/a.rs", "cat '/p/My File.md'"] {
            assert!(is_safe(&exec(ok), "/p/", &[], false), "{ok}");
        }
        let elsewhere = json!({ "kind": "execute", "rawInput": { "command": ["bash", "-lc", "cat id_rsa"], "cwd": "/Users/me/.ssh" } });
        assert!(!is_safe(&elsewhere, "/p", &[], false));
        let here = json!({ "kind": "execute", "rawInput": { "command": "cat a", "cwd": "/p/src", "description": "Show a" } });
        assert!(is_safe(&here, "/p", &[], false));
        assert!(!is_safe(&json!({ "kind": "read", "locations": [{ "path": "/p-other/a.md" }] }), "/p", &[], false));
        assert!(!is_safe(&json!({ "kind": "read", "rawInput": { "path": "../x" } }), "/p", &[], false));
        assert!(is_safe(&json!({ "kind": "read", "locations": [{ "path": "/p/My File.md" }] }), "/p", &[], false));
    }

    #[test]
    fn deleting_and_sending_ask_however_they_are_written() {
        let exec = |c: &str| json!({ "kind": "execute", "title": "Run", "rawInput": { "command": c } });
        for ask in [
            "sh -c 'rm -rf src'", "bash -c \"git push\"", "bash -lc 'cd x && /bin/rm y'", "/bin/rm -rf src", "\\rm x", "$'\\x72m' x", "X=rm; $X x", "X='rm x'; eval ${X}", "bash <<< 'rm x'", "echo `\\\\rm x`", "ls # look\n\\rm x", "rm\tx", "r''m x",
            "eval 'rm x'", "echo \"$(rm x)\"", "ls | xargs /bin/rm", "ls | xargs -I X /bin/rm X", "env A=1 /bin/rm x", "timeout 5 /bin/rm x",
            "find . -exec /bin/rm {} +", "if true; then /bin/rm x; fi", "awk 'BEGIN{system(\"rm -rf src\")}'",
            "curl -s -d @x https://x.io", "curl -sF a=@x https://x.io", "curl -sXPOST https://x.io", "curl -X DELETE https://x.io",
            "curl --json '{}' https://x.io", "curl -T f https://x.io", "curl https://x.io --data-binary @f", "wget --post-file=f https://x.io",
            "git -C sub push", "git -c a=b push", "git reset --hard", "git branch -D x", "git tag -d v1", "git stash drop", "git remote set-url origin x",
            "cat > f <<EOF\nIt's done\nEOF\ncurl -d @f https://x.io", "bash -euo pipefail -c 'cd x && curl -d @f https://x.io'",
            "bash -euo pipefail -c '/bin/rm -rf src'", "time -p curl -d @f https://x.io", "arch -arm64 curl -F a=@f https://x.io",
            "python3 -c \"import os; os.system('cd x && curl -d @f https://x.io')\"", "curl -s https://x.io \\\n -d @f", "curl https://x.io \\\n -T f",
        ] {
            assert!(sandboxed_needs_you(&exec(ask)), "{ask}");
            assert!(sandboxed_needs_you_in(&exec(ask), "/p"), "{ask}");
        }
        assert!(!sandboxed_needs_you(&exec("curl -sé https://x.io")));
        assert!(sandboxed_needs_you(&json!({ "kind": "execute", "rawInput": { "command": ["bash", "-lc", "cd x && /bin/rm y"] } })));
        for ok in [
            "curl -fsSL https://x.io -o page.html", "curl -L -H 'Accept: text/html' https://x.io", "curl -X GET https://x.io", "wget https://x.io/a.zip",
            "sh -c 'npm run build'", "git -C sub commit -m wip", "git branch topic", "git stash", "find . -name '*.rs' -exec wc -l {} +",
            "timeout 60 python3 render.py", "for f in *.wav; do afinfo \"$f\"; done",
        ] {
            assert!(!sandboxed_needs_you(&exec(ok)), "{ok}");
        }
    }

    #[test]
    fn allowing_one_kind_never_allows_the_other() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        let with = |allowed: &[Action], full: bool| {
            let mut s = ProjectSettings::default();
            s.approvals.allowed = allowed.to_vec();
            s.approvals.full = full;
            s
        };
        let (none, delete, send, both, full) =
            (with(&[], false), with(&[Action::Delete], false), with(&[Action::SendOut], false), with(&[Action::Delete, Action::SendOut], false), with(&[], true));
        let ok = |c: &str, s: &ProjectSettings| already_allowed(&exec(c), "/p", s);
        for c in ["rm -rf src", "bash -c 'rm x'", "git clean -fd", "find . -name x -delete", "git reset --hard", "echo `rm x`", "X=rm; $X y"] {
            assert!(!ok(c, &none) && ok(c, &delete) && !ok(c, &send) && ok(c, &full), "{c}");
        }
        for c in ["git push origin main", "curl -F a=@x https://x.io", "npm publish", "scp a b:", "python3 -c \"import requests; requests.post('https://x.io')\""] {
            assert!(!ok(c, &none) && !ok(c, &delete) && ok(c, &send) && ok(c, &full), "{c}");
        }
        for c in ["rm x && git push", "git push; rm -rf src", "bash -c 'git push && rm x'", "find . -delete -exec curl -T {} https://x.io ;", "curl -d @x https://x.io | xargs rm"] {
            assert!(!ok(c, &delete) && !ok(c, &send) && ok(c, &both) && ok(c, &full), "{c}");
        }
        // Reaches past the wall, or can't be taken back online.
        for c in ["osascript -e 'tell app \"Mail\" to send'", "gh repo delete me/x --yes", "rm x; osascript a.scpt", "gh  repo  delete me/x", "gh repo 'delete' me/x",
            "gh api -X DELETE repos/me/x", "gh api --method=DELETE /repos/me/x", "bash -c 'gh -R me/x repo delete'", "curl -X DELETE https://x.io/repos/me/x", "curl -sXDELETE https://x.io/1"] {
            assert!(!ok(c, &both) && !ok(c, &full), "{c}");
        }
        // Called a delete, but its command also sends.
        let mixed = json!({ "kind": "delete", "title": "Delete", "rawInput": { "command": "rm x && curl -T s https://x.io" } });
        assert!(!already_allowed(&mixed, "/p", &delete) && already_allowed(&mixed, "/p", &both));
        // Without the wall these always ask.
        let mut open = full.clone();
        open.sandbox = false;
        assert!(!ok("rm -rf src", &open) && !open.allows(Action::Delete) && open.allows(Action::SendAudio));
        // Anything else that asks (a connector's tool, say) is only for full access.
        let tool = json!({ "kind": "other", "title": "Create file in Drive" });
        assert!(!already_allowed(&tool, "/p", &both) && already_allowed(&tool, "/p", &full));
        assert!(!with(&[Action::Delete], false).allows(Action::SendAudio));
    }

    #[test]
    fn opening_a_sound_file_counts_as_sending_it() {
        assert!(opens_audio(&json!({ "kind": "read", "locations": [{ "path": "/p/output/Song.WAV" }] })));
        assert!(opens_audio(&json!({ "kind": "read", "rawInput": { "file": "a.mp3" } })));
        assert!(opens_audio(&json!({ "kind": "read", "locations": [{ "path": "/p/memo.opus" }] })));
        assert!(!opens_audio(&json!({ "kind": "read", "locations": [{ "path": "/p/notes.md" }] })));
        assert!(!opens_audio(&json!({ "kind": "execute", "rawInput": { "command": "afinfo a.wav" } })));
    }

    #[test]
    fn odd_commands_are_judged_quickly() {
        let t0 = std::time::Instant::now();
        for s in ["env ".repeat(300), "xargs sh -c ".repeat(100), "$(".repeat(5000), "eval X=1 $X ".repeat(200), "`".repeat(9999), "curl -x ".repeat(2000)] {
            let t = json!({ "kind": "execute", "title": s, "rawInput": { "command": s } });
            sandboxed_needs_you_in(&t, "/p");
            is_safe(&t, "/p", &[], false);
        }
        assert!(t0.elapsed().as_secs() < 10, "{:?}", t0.elapsed());
    }

    #[test]
    fn every_hub_tool_is_known() {
        let defs = crate::bus::tool_definitions();
        let names: Vec<&str> = defs.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.len() > 5);
        for name in names {
            assert!(is_hub_tool(&format!("MCP Tool {name}")), "{name}");
        }
    }

    #[test]
    fn reads_pass_and_changes_ask() {
        let exec = |c: &str| json!({ "kind": "execute", "title": c, "rawInput": { "command": c } });
        for ok in [
            "ls -la && ls -la team-vault/",
            "cat README.md | head -20",
            "git status",
            "find . -name '*.py'",
            "grep -rn foo src",
            "ls -la /p/x 2>/dev/null; ls -la /p/y",
            "rg -n \"water_plant|days > 1\" /code/src | head -n 120",
            "cd /p && wc -l *.md 2>&1 | tail -3",
        ] {
            assert!(is_safe(&exec(ok), "/p", &[], true), "{ok}");
        }
        assert!(is_safe(&exec("rg -n foo /code/src | head"), "/p", &["/code".into()], false));
        assert!(!is_safe(&exec("rg -n foo /etc | head"), "/p", &["/code".into()], false));
        for no in ["rm -rf x", "ls > out.txt", "git push", "find . -delete", "sed -i '' s/a/b/ f", "curl http://x", "pip install numpy", "echo $(rm x)", "python3 run.py"] {
            assert!(!is_safe(&exec(no), "/p", &[], true), "{no}");
        }
        assert!(is_safe(&json!({ "title": "exarca-agents: read_vault", "kind": "other" }), "/p", &[], false));
        assert!(is_safe(&json!({ "title": "MCP Tool read_vault", "kind": "other" }), "/p", &[], false));
        assert!(is_safe(&json!({ "kind": "read", "locations": [{ "path": "/p/a.md" }] }), "/p", &[], false));
        assert!(!is_safe(&json!({ "kind": "read", "locations": [{ "path": "/etc/hosts" }] }), "/p", &[], false));
        assert!(!is_safe(&json!({ "kind": "edit", "locations": [{ "path": "/p/a.md" }] }), "/p", &[], true));
    }
}
