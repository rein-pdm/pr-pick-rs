//! Print the next open pull request to handle for rein pr-pick.

mod error;
mod github;
mod pick;
mod state;
mod target;

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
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
    match run(&args) {
        Ok(out) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&out).expect("output serializes")
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "{err}");
            ExitCode::from(
                if matches!(err, error::Error::Shared(error::Shared::Usage)) {
                    2
                } else {
                    1
                },
            )
        }
    }
}

fn run(args: &[String]) -> Result<Output, error::Error> {
    if args.is_empty() {
        return Err(error::Shared::Usage.into());
    }
    let targets = args
        .iter()
        .map(|a| target::normalize(a))
        .collect::<Result<Vec<_>, _>>()?;
    let files = state::open()?;

    let mut lines = Vec::new();
    for t in &targets {
        lines.extend(github::list_candidates(t)?);
    }
    let mut refs = Vec::new();
    for repo in github::repos_of(&lines) {
        refs.extend(github::list_refs(&repo)?);
    }

    let state_map = state::read(&files.state, "record of picks")?;
    let mut ready_map = state::read(&files.ready, "ready cache")?;
    let mut ready = HashSet::new();
    for c in &lines {
        let reviewed = state_map
            .get(&c.url)
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("reviewed:"));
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
                let Some(task) = pr_task(&pr_state_script()?, &c.url) else {
                    continue;
                };
                ready_map.insert(
                    c.url.clone(),
                    serde_json::json!({"t": c.updated, "task": task}),
                );
                state::write(&files.ready, &ready_map)?;
                task
            }
        };
        if task == "merge" {
            ready.insert(c.url.clone());
        }
    }

    let at_map = state::read(&files.at, "record of seen update times")?;
    Ok(
        match pick::next(&lines, &state_map, &at_map, &ready, &refs)? {
            Some(p) => Output {
                pr: p.pr,
                pass: p.pass,
                retry: p.retry,
                none: false,
            },
            None => Output {
                pr: "-".into(),
                pass: "0".into(),
                retry: false,
                none: true,
            },
        },
    )
}

/// The pr-handling `pr-state.sh` script that reports a pull request's task.
fn pr_state_script() -> Result<PathBuf, error::Error> {
    if let Some(script) = env::var("REIN_PR_STATE_SH").ok().filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(script));
    }
    let dir = cleanup_next_issue_getter::state::home()?
        .join(".config/rein/programs/npm/node_modules/pr-handling");
    Ok(fs::canonicalize(&dir)
        .unwrap_or(dir)
        .join("scripts/pr-state.sh"))
}

/// Run `pr-state.sh` for one pull request and return its `task`, or `None` on failure.
fn pr_task(script: &Path, url: &str) -> Option<String> {
    let out = Command::new("bash")
        .arg(script)
        .arg(url)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text.trim().is_empty() {
        return Some(String::new());
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Some(String::new());
    };
    Some(match parsed.get("task") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "null".into(),
    })
}
