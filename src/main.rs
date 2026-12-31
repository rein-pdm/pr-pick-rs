//! Print the next open pull request to handle for rein pr-pick.

mod error;
mod github;
mod pick;
mod state;
mod target;

use error::Error;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

#[derive(Serialize)]
struct Output {
    pr: String,
    pass: String,
    retry: bool,
    none: bool,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: pr-pick-rs <owner|owner/repo>...");
        return ExitCode::from(2);
    }
    match run(&args) {
        Ok(out) => {
            println!("{}", serde_json::to_string_pretty(&out).expect("output serializes"));
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::from(1)
        }
    }
}

fn run(args: &[String]) -> Result<Output, String> {
    let targets = args.iter().map(|a| target::normalize(a)).collect::<Result<Vec<_>, _>>()?;
    let files = state::open().map_err(|e| e.to_string())?;

    let mut lines = Vec::new();
    for t in &targets {
        lines.extend(github::list_candidates(t).map_err(|e| e.to_string())?);
    }
    let mut refs = Vec::new();
    for repo in github::repos_of(&lines) {
        refs.extend(github::list_refs(&repo).map_err(|e| e.to_string())?);
    }

    let state_map = state::read(&files.state).map_err(|e| e.to_string())?;
    let mut ready_map = state::read(&files.ready).map_err(|e| e.to_string())?;
    let mut ready = HashSet::new();
    for c in &lines {
        let reviewed = state_map.get(&c.url).and_then(Value::as_str).is_some_and(|s| s.starts_with("reviewed:"));
        if !reviewed {
            continue;
        }
        let cached = ready_map
            .get(&c.url)
            .filter(|e| e.get("t").and_then(Value::as_str) == Some(c.updated.as_str()))
            .and_then(|e| e.get("task"))
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let task = match cached {
            Some(task) => task,
            None => {
                // A failed state check skips that pull request; it never stops the picker.
                let script = pr_state_script().map_err(|e| e.to_string())?;
                let task = match pr_task(&script, &c.url) {
                    Ok(task) => task,
                    Err(e) => {
                        error::report("warn", &e);
                        continue;
                    }
                };
                ready_map.insert(c.url.clone(), serde_json::json!({"t": c.updated, "task": task}));
                state::write(&files.ready, &ready_map).map_err(|e| e.to_string())?;
                task
            }
        };
        if task == "merge" {
            ready.insert(c.url.clone());
        }
    }

    let at_map = state::read(&files.at).map_err(|e| e.to_string())?;
    Ok(match pick::next(&lines, &state_map, &at_map, &ready, &refs, &files.state).map_err(|e| e.to_string())? {
        Some(p) => Output { pr: p.pr, pass: p.pass, retry: p.retry, none: false },
        None => Output { pr: "-".into(), pass: "0".into(), retry: false, none: true },
    })
}

/// The pr-handling `pr-state.sh` script that reports a pull request's task.
fn pr_state_script() -> Result<PathBuf, Error> {
    if let Some(v) = env::var_os("REIN_PR_STATE_SH").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(v));
    }
    let dir = state::home()?.join(".config/rein/programs/npm/node_modules/pr-handling");
    Ok(fs::canonicalize(&dir).unwrap_or(dir).join("scripts/pr-state.sh"))
}

/// Run `pr-state.sh` for one pull request and return its string `task`.
fn pr_task(script: &Path, url: &str) -> Result<String, Error> {
    let fail = |detail: String| Error::PrState { script: script.to_path_buf(), url: url.into(), detail };
    let out = Command::new("bash")
        .arg(script)
        .arg(url)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| fail(format!("cannot run bash: {e}")))?;
    if !out.status.success() {
        return Err(fail(format!("exit status {}: {}", out.status, error::one_line(&out.stderr))));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text.trim().is_empty() {
        return Err(fail("empty output".into()));
    }
    let parsed: Value = serde_json::from_str(&text).map_err(|e| fail(format!("invalid JSON: {e}")))?;
    match parsed.get("task") {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(fail("no string task".into())),
    }
}
