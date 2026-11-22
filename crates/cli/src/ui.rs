//! Messages for people (on stderr) and data for programs (JSON on stdout).
//!
//! Messages follow the tidyverse style: a symbol, then one line stating what happened, then
//! bullets with details. Colours are used only on a terminal and never when `NO_COLOR` is set.

use std::fs::File;
use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::Mutex;

use rok_core::ops::Change;

use crate::progress::{Mode, Progress};

pub struct Ui {
    color: bool,
    progress: Mode,
    /// Answer yes to every question (`--yes`).
    pub yes: bool,
    /// Also print structured results as JSON on stdout (`--json`).
    pub json: bool,
    /// Questions already answered yes, by id (`--confirmed`, used by the R package).
    confirmed: Vec<String>,
    /// Optional questions answered no, by id (`--declined`, used by the R package).
    declined: Vec<String>,
    /// Where messages and events go instead of stderr (`--events`, used by the R package).
    events: Option<Mutex<File>>,
}

/// A question that someone must answer, raised when rok runs for a program: with `--json` and
/// no terminal, as the R package calls it. Nothing has been changed yet. The program asks the
/// question, then runs rok again with `--confirmed <id>` (yes/no) or `<flag> <value>` (a choice).
/// No to an `optional` question is `--declined <id>`; no to another one cancels the command.
#[derive(Debug)]
pub struct NeedsAnswer {
    pub id: String,
    pub question: String,
    pub default: bool,
    pub optional: bool,
    /// For a choice: (value, label) of each option, and the flag that passes the value.
    pub options: Vec<(String, String)>,
    pub flag: Option<String>,
}

impl std::fmt::Display for NeedsAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (needs an answer)", self.question)
    }
}

impl std::error::Error for NeedsAnswer {}

impl NeedsAnswer {
    pub fn to_json(&self) -> serde_json::Value {
        let mut needs = serde_json::json!({
            "id": self.id,
            "question": self.question,
            "default": self.default,
        });
        if self.optional {
            needs["optional"] = true.into();
        }
        if let Some(flag) = &self.flag {
            needs["flag"] = flag.as_str().into();
            needs["options"] = self
                .options
                .iter()
                .map(|(value, label)| serde_json::json!({ "value": value, "label": label }))
                .collect();
        }
        serde_json::json!({ "needs": needs })
    }
}

const BOLD: &str = "1";
const GREEN: &str = "32";
const RED: &str = "31";
const YELLOW: &str = "33";
const BLUE: &str = "34";
const CYAN: &str = "36";
const BOLD_YELLOW: &str = "1;33";

impl Ui {
    /// With `events`, messages and events go to that file. (The R package reads it while rok
    /// runs; on Windows, R cannot read a file it redirected stderr to until rok exits.)
    pub fn new(
        yes: bool,
        json: bool,
        confirmed: Vec<String>,
        declined: Vec<String>,
        events: Option<&Path>,
    ) -> std::io::Result<Ui> {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let events = events.map(File::create).transpose()?.map(Mutex::new);
        let progress = if events.is_some() {
            Mode::Events
        } else {
            Mode::detect()
        };
        let color = if events.is_some() {
            !no_color && std::env::var_os("ROK_COLOR").is_some_and(|v| v == "1")
        } else {
            progress == Mode::Bars && !no_color
        };
        Ok(Ui {
            color,
            progress,
            yes,
            json,
            confirmed,
            declined,
            events,
        })
    }

    pub fn color(&self) -> bool {
        self.color
    }

    /// Whether messages are going to the R package (`--events`).
    pub fn is_r(&self) -> bool {
        self.events.is_some()
    }

    /// Shows the progress of downloads on stderr.
    pub fn transfers(&self) -> Progress<'_> {
        Progress::new(self, self.progress)
    }

    /// An event for the R package (`--events`): a line that starts with \x01.
    pub fn event(&self, kind: &str, value: &str) {
        self.line(&format!("\x01{kind} {value}"));
    }

    /// Writes `s` as it is: to stderr, or to the events file.
    pub fn write_raw(&self, s: &str) {
        match &self.events {
            Some(file) => {
                let mut file = file.lock().unwrap_or_else(|e| e.into_inner());
                let _ = file.write_all(s.as_bytes());
                let _ = file.flush();
            }
            None => {
                let mut err = std::io::stderr().lock();
                let _ = err.write_all(s.as_bytes());
                let _ = err.flush();
            }
        }
    }

    fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }

    fn line(&self, s: &str) {
        self.write_raw(&format!("{s}\n"));
    }

    /// A line without a symbol.
    pub fn line_plain(&self, msg: &str) {
        self.line(msg);
    }

    /// A section heading.
    pub fn heading(&self, msg: &str) {
        self.line(&self.paint(BOLD, msg));
    }

    /// A suggested next step.
    pub fn hint(&self, msg: &str) {
        self.line(&format!("  {} {msg}", self.paint(CYAN, "→")));
    }

    fn prefixed(&self, code: &str, symbol: &str, msg: &str) {
        let mut lines = msg.lines();
        if let Some(first) = lines.next() {
            self.line(&format!("{} {first}", self.paint(code, symbol)));
        }
        for l in lines {
            self.line(&format!("  {l}"));
        }
    }

    pub fn success(&self, msg: &str) {
        self.prefixed(GREEN, "✔", msg);
    }

    pub fn info(&self, msg: &str) {
        self.prefixed(CYAN, "ℹ", msg);
    }

    /// The line `info` prints, for R to show later.
    pub fn info_line(&self, msg: &str) -> String {
        format!("{} {msg}", self.paint(CYAN, "ℹ"))
    }

    pub fn warn(&self, msg: &str) {
        self.prefixed(YELLOW, "!", msg);
    }

    pub fn error(&self, msg: &str) {
        self.prefixed(RED, "✖", msg);
    }

    pub fn bullet(&self, msg: &str) {
        self.line(&format!("  • {msg}"));
    }

    /// A progress message, such as "Downloading 12 packages".
    pub fn step(&self, msg: &str) {
        self.line(&format!("  {msg}"));
    }

    /// Lists changed packages: `+` added, `-` removed, `↑` upgraded, `↓` downgraded. A new
    /// major version is marked, since it may break code.
    pub fn changes(&self, changes: &[Change]) {
        for c in changes {
            let note = c
                .note
                .as_ref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            let s = match (&c.from, &c.to) {
                (None, Some(to)) => format!("{} {} {to}", self.paint(GREEN, "+"), c.name),
                (Some(from), None) => format!("{} {} {from}", self.paint(RED, "-"), c.name),
                (Some(from), Some(to)) if to > from => {
                    let major = to.parts()[0] > from.parts()[0];
                    let mark = if major {
                        format!(" {}", self.paint(BOLD_YELLOW, "(new major version)"))
                    } else {
                        String::new()
                    };
                    format!("{} {} {from} → {to}{mark}", self.paint(BLUE, "↑"), c.name)
                }
                (Some(from), Some(to)) if to == from => {
                    format!("{} {} {to}", self.paint(BLUE, "~"), c.name)
                }
                (Some(from), Some(to)) => {
                    format!("{} {} {from} → {to}", self.paint(YELLOW, "↓"), c.name)
                }
                (None, None) => continue,
            };
            self.line(&format!("  {s}{note}"));
        }
    }

    /// A package kept at its version, with the reason.
    pub fn held(&self, name: &str, version: &str, reason: &str) {
        self.line(&format!(
            "  {} {name} {version} ({reason})",
            self.paint(CYAN, "=")
        ));
    }

    /// The symbol for a status level.
    pub fn level(&self, level: rok_core::status::Level, msg: &str) {
        match level {
            rok_core::status::Level::Error => self.error(msg),
            rok_core::status::Level::Warning => self.warn(msg),
            rok_core::status::Level::Info => self.info(msg),
        }
    }

    /// Whether someone can answer on the terminal. Not when rok runs for the R package
    /// (`--events`), even from a terminal: R shows only what goes to the events file, so a
    /// question asked here would wait for an answer without being seen.
    fn can_ask(&self) -> bool {
        self.events.is_none() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    /// Asks a yes/no question, identified by `id`. With `--yes` (or `--confirmed <id>`) the
    /// answer is yes. Without a terminal there is no one to ask: for a program (`--json`) the
    /// question is returned as [`NeedsAnswer`], otherwise it is an error that tells how to
    /// proceed.
    pub fn confirm(&self, id: &str, question: &str, default: bool) -> anyhow::Result<bool> {
        if self.yes || self.confirmed.iter().any(|c| c == id) {
            return Ok(true);
        }
        if !self.can_ask() {
            if self.json {
                return Err(NeedsAnswer {
                    id: id.to_string(),
                    question: question.to_string(),
                    default,
                    optional: false,
                    options: Vec::new(),
                    flag: None,
                }
                .into());
            }
            anyhow::bail!(
                "{question}\nThis needs confirmation; run again with `--yes` to proceed."
            );
        }
        self.prompt(question, default)
    }

    /// Asks a yes/no question whose no answer lets the command go on (unlike [`Ui::confirm`]).
    /// With `--yes` (or `--confirmed <id>`) the answer is yes, with `--declined <id>` no. For a
    /// program (`--json`) without a terminal, the question is returned as an optional
    /// [`NeedsAnswer`]; with neither, no one can answer, and the answer is no.
    pub fn offer(&self, id: &str, question: &str, default: bool) -> anyhow::Result<bool> {
        if self.yes || self.confirmed.iter().any(|c| c == id) {
            return Ok(true);
        }
        if self.declined.iter().any(|c| c == id) {
            return Ok(false);
        }
        if !self.can_ask() {
            if self.json {
                return Err(NeedsAnswer {
                    id: id.to_string(),
                    question: question.to_string(),
                    default,
                    optional: true,
                    options: Vec::new(),
                    flag: None,
                }
                .into());
            }
            return Ok(false);
        }
        self.prompt(question, default)
    }

    /// Asks on the terminal. An empty answer is the default; the end of the input cancels.
    fn prompt(&self, question: &str, default: bool) -> anyhow::Result<bool> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        loop {
            let _ = write!(
                std::io::stderr(),
                "{} {question} {hint} ",
                self.paint(CYAN, "?")
            );
            let _ = std::io::stderr().flush();
            let mut answer = String::new();
            if std::io::stdin().lock().read_line(&mut answer)? == 0 {
                // The input ended (Ctrl-D): that is no answer, not the default.
                let _ = writeln!(std::io::stderr());
                anyhow::bail!("Cancelled. Nothing was changed.");
            }
            match answer.trim().to_ascii_lowercase().as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => self.info("Please answer y or n."),
            }
        }
    }

    /// Asks to pick one of `options` ((value, label), numbered from 1; the first is the
    /// default). With `--yes` the first is picked. Without a terminal, a program (`--json`)
    /// gets a [`NeedsAnswer`]; otherwise it is an error that says to pass `flag <value>`.
    pub fn choose(
        &self,
        id: &str,
        question: &str,
        options: &[(String, String)],
        flag: &str,
    ) -> anyhow::Result<usize> {
        if options.is_empty() {
            anyhow::bail!("No options available for: {question}");
        }
        if self.yes {
            return Ok(0);
        }
        if !self.can_ask() {
            if self.json {
                return Err(NeedsAnswer {
                    id: id.to_string(),
                    question: question.to_string(),
                    default: true,
                    optional: false,
                    options: options.to_vec(),
                    flag: Some(flag.to_string()),
                }
                .into());
            }
            let mut msg = question.to_string();
            for (i, (value, label)) in options.iter().enumerate() {
                msg.push_str(&format!("\n  {}. {label} ({flag} {value})", i + 1));
            }
            anyhow::bail!("{msg}\nThis needs a choice; run again with one of the flags shown.");
        }
        self.line(&format!("{} {question}", self.paint(CYAN, "?")));
        for (i, (_, label)) in options.iter().enumerate() {
            self.line(&format!("  {}. {label}", i + 1));
        }
        loop {
            let _ = write!(std::io::stderr(), "  Choose 1-{} [1]: ", options.len());
            let _ = std::io::stderr().flush();
            let mut answer = String::new();
            if std::io::stdin().lock().read_line(&mut answer)? == 0 {
                let _ = writeln!(std::io::stderr());
                anyhow::bail!("Cancelled. Nothing was changed.");
            }
            match answer.trim() {
                "" => return Ok(0),
                a => match a.parse::<usize>() {
                    Ok(n) if (1..=options.len()).contains(&n) => return Ok(n - 1),
                    _ => self.info(&format!(
                        "Please enter a number between 1 and {}.",
                        options.len()
                    )),
                },
            }
        }
    }

    /// Prints a JSON result on stdout when `--json` was given.
    pub fn result(&self, value: serde_json::Value) {
        if self.json {
            println!("{value}");
        }
    }
}

/// Displays `path` relative to the user's home directory (`~/...`) when inside it.
pub fn home_relative(path: &Path) -> String {
    match std::env::home_dir() {
        Some(home) if path.starts_with(&home) => {
            format!(
                "~{}{}",
                std::path::MAIN_SEPARATOR,
                path.strip_prefix(&home).unwrap_or(path).display()
            )
        }
        _ => path.display().to_string(),
    }
}

/// The JSON form of package changes.
pub fn changes_json(changes: &[Change]) -> serde_json::Value {
    changes
        .iter()
        .map(|c| {
            serde_json::json!({
                "name": c.name,
                "from": c.from.as_ref().map(|v| v.to_string()),
                "to": c.to.as_ref().map(|v| v.to_string()),
                "note": c.note,
            })
        })
        .collect()
}
