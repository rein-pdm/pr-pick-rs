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
    thread,
};

/// Most `gh` and `pr-state.sh` calls that run at once.
const LIMIT: usize = 8;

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

    let lines = list_all(&targets, github::list_candidates)?;
    let repos: Vec<String> = github::repos_of(&lines).into_iter().collect();
    let refs = list_all(&repos, github::list_refs)?;

    let state_map = state::read(&files.state, "record of picks")?;
    let mut ready_map = state::read(&files.ready, "ready cache")?;
    let reviewed: Vec<&github::Candidate> = lines
        .iter()
        .filter(|c| {
            state_map
                .get(&c.url)
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("reviewed:"))
        })
        .collect();

    // One check per URL, even when two targets list it.
    let mut seen = HashSet::new();
    let stale: Vec<&github::Candidate> = reviewed
        .iter()
        .copied()
        .filter(|c| fresh_task(&ready_map, c).is_none() && seen.insert(c.url.as_str()))
        .collect();
    if !stale.is_empty() {
        match pr_state_script() {
            Some(script) => {
                run_chunks(
                    &stale,
                    |c| pr_task(&script, &c.url),
                    |chunk, tasks| {
                        let mut added = false;
                        for (c, task) in chunk.iter().zip(tasks) {
                            // A failed state check skips that pull request; it never stops the picker.
                            if let Some(task) = task {
                                ready_map.insert(
                                    c.url.clone(),
                                    serde_json::json!({"t": c.updated, "task": task}),
                                );
                                added = true;
                            }
                        }
                        if added {
                            state::write(&files.ready, &ready_map)
                        } else {
                            Ok(())
                        }
                    },
                )?;
            }
            // No script to run: skip the checks, as for any other failed check.
            None => {
                let _ = writeln!(io::stderr(), "{}", error::Error::NoPrStateHome);
            }
        }
    }

    let mut ready = HashSet::new();
    for c in &reviewed {
        if fresh_task(&ready_map, c).as_deref() == Some("merge") {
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
fn pr_state_script() -> Option<PathBuf> {
    if let Some(script) = env::var("REIN_PR_STATE_SH").ok().filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(script));
    }
    let dir = cleanup_next_issue_getter::state::home()
        .ok()?
        .join(".config/rein/programs/npm/node_modules/pr-handling");
    Some(
        fs::canonicalize(&dir)
            .unwrap_or(dir)
            .join("scripts/pr-state.sh"),
    )
}

/// Run `work` on each item, `LIMIT` at a time. `done` gets each chunk's results in input order; its error stops the run.
fn run_chunks<T: Sync, R: Send, E>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
    mut done: impl FnMut(&[T], Vec<R>) -> Result<(), E>,
) -> Result<(), E> {
    let work = &work;
    for chunk in items.chunks(LIMIT) {
        let results = thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|item| s.spawn(move || work(item)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("worker thread panicked"))
                .collect::<Vec<R>>()
        });
        done(chunk, results)?;
    }
    Ok(())
}

/// Run one `gh` list per name, in parallel. Rows keep the order of the names.
fn list_all<T: Send>(
    names: &[String],
    list: impl Fn(&str) -> Result<Vec<T>, error::Error> + Sync,
) -> Result<Vec<T>, error::Error> {
    let mut all = Vec::new();
    run_chunks(
        names,
        |name| list(name),
        |_, results| -> Result<(), error::Error> {
            for rows in results {
                all.extend(rows?);
            }
            Ok(())
        },
    )?;
    Ok(all)
}

/// The task that the cache holds for this pull request, when its entry is for the current update time.
fn fresh_task(ready_map: &state::Json, c: &github::Candidate) -> Option<String> {
    ready_map
        .get(&c.url)
        .filter(|e| e.get("t").and_then(Value::as_str) == Some(c.updated.as_str()))
        .and_then(|e| e.get("task"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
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
